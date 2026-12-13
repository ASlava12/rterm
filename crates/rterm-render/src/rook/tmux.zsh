if [[ -n ${ZSH_VERSION-} && -o promptpercent ]]; then case ${PS1-} in *"[rt:$$:%?] ");; *) PS1="${PS1-}[rt:$$:%?] ";; esac; fi
