#!/bin/bash

HERE="$(dirname "$0")"

cd "$HERE" || exit 1

print-mail() {
  local path
  path="$1"
  awk -F: '
  BEGIN { IGNORECASE=1 }
  {
      value=substr($0, index($0, ":")+1)
      gsub(/^[ \t]+/, "", value )
      gsub(/[ \t]+$/, "", value)
      vals[toupper($1)] = value
  }
  END {
    printf "\tTO: %s | FROM: %s | SUBJECT: %s\n" , vals["TO"], vals["FROM"], vals["SUBJECT"]
  }' \
    "$path"
}

usage() {
  echo "Usage: $0 [MINUTES]"
  echo "Falls MINUTES angegeben wird, werden nur Mails der letzten MINUTES Minuten gefunden"
}

FILE_FIND_ARGS=()

for arg in "$@"; do
  case "$arg" in
  -h | --help)
    usage
    exit
    ;;
  *)
    if [ "${#FILE_FIND_ARGS}" -gt 0 ]; then
      usage
      echo "Zu viele Optionen"
      exit
    fi
    FILE_FIND_ARGS+=("-cmin" "-$arg")
    ;;
  esac
done

while IFS= read -r line; do
  no_new="${line%/*}"
  user="${no_new##*/}"
  case "${no_new%/*}" in
  */*qed-verein.de)
    box="qed"
    ;;
  *)
    box="*"
    ;;
  esac

  echo "$user@$box"
  while IFS= read -r mail; do
    print-mail "$mail"
  done < <(find "$line" -type f "${FILE_FIND_ARGS[@]}")
done < <(find . -type d -name new | sort)
