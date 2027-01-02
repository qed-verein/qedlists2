#!/bin/bash

HERE="$(dirname "$0")"

declare -A DEFAULTS
DEFAULTS=(
  [TO]="foo@qed-verein.de"
  [FROM]="me@localhost"
  [SUBJECT]="Mail von $(date '+%F %T')"
)

declare -A ARE_SET

cd "$HERE" || exit 1

echo "Im Folgenden lässt sich eine E-Mail schreiben:
 1. Header 'KEY: VALUE' zeilenweise angeben 
 2. [Optional] Zeile freilassen und dann den body eingeben
 3. Die Eingabe wird durch Ctrl+D beendet
Falls nicht gesetzt werden jeweils diese default Header vorangesetzt.
Der Envelope-Sender (Return-Path) lässt sich über die Umgebungsvariable ENVELOPE_FROM setzen,
sonst benutzt postfix den ausführenden Nutzer (root@postfix.test).

"

for key in "${!DEFAULTS[@]}"; do
  echo " - $key: ${DEFAULTS[$key]}"
  ARE_SET[$key]=0
done

input=$(cat)

while IFS= read -r line; do
  key=${line%%:*}
  if [[ -v ARE_SET[$key] ]]; then
    ARE_SET[$key]=1
  fi
done <<<"$input"

{
  for key in "${!DEFAULTS[@]}"; do
    if [ "${ARE_SET[$key]}" -eq 0 ]; then
      echo "$key: ${DEFAULTS[$key]}"
    fi
  done
  echo "$input"
} | docker compose exec -T postfix sendmail -t ${ENVELOPE_FROM:+-f "$ENVELOPE_FROM"}
