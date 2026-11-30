#!/bin/sh
# Double-click in Finder to start JAIne from the folder this file is in.
# Closing the terminal window, or pressing Ctrl+C, stops JAIne.
cd "$(dirname "$0")" || exit 1
./bin/jaine-agent web
status=$?
if [ "$status" -ne 0 ]; then
  echo
  echo "JAIne kunde inte starta (felkod $status). Se README.md, avsnittet Felsökning."
  printf 'Tryck på Retur för att stänga.'
  read -r _
fi
exit "$status"
