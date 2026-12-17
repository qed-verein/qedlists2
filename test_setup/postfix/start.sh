#!/bin/sh
# Every connection to port 2580 gets the current mail queue and is then closed.
nc -lk -p 2580 -e postqueue -j &
exec postfix start-fg
