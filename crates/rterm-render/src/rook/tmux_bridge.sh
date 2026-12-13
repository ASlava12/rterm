# The caller supplies only validated literal profile, pane and attachment IDs.
# Terminal input is passed to send-keys -H as hex, never parsed as shell code.
set -efu
export LC_ALL=C
socket="rterm-$1"
target="%$2"
nonce=$3
meta() {
    tmux -L "$socket" display-message -p -t "$target" '#{@rterm_instance} #{pane_id} #{?pane_dead,dead,#{?pane_in_mode,copy,#{?synchronize-panes,sync,ok}}} #{pane_width} #{pane_height} #{cursor_x} #{cursor_y} #{alternate_on} #{pane_current_command}'
}
sample() {
    state=$(meta) || exit 1
    case "$state" in "$nonce $target ok "*) ;; *) exit 1 ;; esac
    image=$(tmux -L "$socket" capture-pane -pe -t "$target") || exit 1
    [ "${#image}" -le 1048576 ] || exit 1
}
while IFS= read -r op; do
    case "$op" in
        select\ *)
            # Navigation never takes a snapshot or injects keystrokes.
            from=${op#select }
            case "$from" in ''|*[!0-9]*) exit 1 ;; esac
            origin="#{&&:#{==:#{session_name},$1},#{&&:#{window_active},#{pane_active}}}"
            guard="#{&&:#{==:#{@rterm_instance},$nonce},#{&&:#{==:#{session_name},$1},#{==:#{?synchronize-panes,1,#{?pane_in_mode,1,#{?pane_dead,1,0}}},0}}}"
            jump="select-window -t $target ; select-pane -t $target ; display-message -p selected"
            tmux -L "$socket" if-shell -F -t "%$from" "$origin" "if-shell -F -t $target '$guard' '$jump' 'display-message -p refused'" "display-message -p refused"
            exit
            ;;
        history\ *)
            # Read-only one-shot channel. Filter on the host so older
            # commands never cross the wire. No model-supplied expression.
            arg=${op#history }
            tag=${arg%:*}
            code=${arg#*:}
            case "$tag" in rt*) ;; *) exit 1 ;; esac
            case "${tag#rt}" in *[!0-9a-f]*) exit 1 ;; esac
            case "$code" in ''|*[!0-9]*) exit 1 ;; esac
            [ "${#tag}" = 18 ] && [ "${#code}" -le 3 ] && [ "$code" -le 255 ] || exit 1
            guard() {
                tmux -L "$socket" display-message -p -t "$target" '#{@rterm_instance} #{session_name} #{pane_id} #{pane_dead} #{pane_in_mode} #{?synchronize-panes,1,0} #{alternate_on}'
            }
            expected="$nonce $1 $target 0 0 0 0"
            [ "$(guard)" = "$expected" ] || exit 1
            image=$(tmux -L "$socket" capture-pane -pJe -S -2000 -t "$target" |
                awk -v start="[$tag]" -v stop="[$tag:$code]" '
                    { sub(/ +$/, "") }
                    $0 == start { if (begun++) exit 1; reading=1 }
                    reading {
                        size += length($0) + 1
                        if (size > 262144) exit 1
                        print
                    }
                    $0 == stop { if (!reading) exit 1; reading=0; done=1 }
                    END { if (!done) exit 1 }
                ') || exit 1
            [ "$(guard)" = "$expected" ] || exit 1
            printf '%s %s %s\n%s' "${#image}" "$nonce" "$target" "$image"
            exit
            ;;
        read)
            sample
            saved=$state
            screen=$image
            printf '%s %s\n%s' "${#image}" "$state" "$image"
            ;;
        write\ *)
            hex=${op#write }
            case "$hex" in ''|*[!0-9a-f\ ]*) exit 1 ;; esac
            sample
            [ "$state" = "$saved" ] && [ "$image" = "$screen" ] || exit 1
            guard="#{&&:#{==:#{@rterm_instance},$nonce},#{&&:#{==:#{pane_id},$target},#{==:#{?synchronize-panes,1,#{?pane_in_mode,1,#{?pane_dead,1,0}}},0}}}"
            tmux -L "$socket" if-shell -F -t "$target" "$guard" "send-keys -H -t $target $hex ; display-message -p sent" "display-message -p refused"
            unset saved screen
            ;;
        *) exit 1 ;;
    esac
done
