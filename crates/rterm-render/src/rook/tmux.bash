if [[ -n ${BASH_VERSION-} ]] && shopt -q promptvars; then case ${PS1-} in *'[rt:$$:$?] ');; *) PS1="${PS1-}"'[rt:$$:$?] ';; esac; fi
