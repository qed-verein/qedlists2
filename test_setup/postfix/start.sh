#!/bin/sh
# Every connection to port 2580 gets the current mail queue and is then closed.
nc -lk -p 2580 -e postqueue -j &
# The directory of the Unix socket is mounted from the host and belongs to the host
# user, but postfix creates the socket as its own user. If it can't, it exits with
# code 1 before it is able to log anything.
chmod 777 /var/spool/postfix/public/russell
exec postfix start-fg
