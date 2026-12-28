FROM alpine:3.22
RUN apk add --no-cache postfix postfix-pcre
COPY main.cf /etc/postfix/main.cf
# SMTP on a Unix socket as well. The name is relative to the queue directory,
# private=n puts it under public/: /var/spool/postfix/public/russell/smtp.
# smtpd treats clients of a Unix socket as 127.0.0.1.
# Done this way to keep the default master.cf
RUN echo 'russell/smtp unix n - n - - smtpd' >> /etc/postfix/master.cf
COPY any_domain.pcre /etc/postfix/
# smtpd locks pid/unix.<service name>, and the slash in russell/smtp makes that a
# subdirectory, which postfix doesn't create itself.
RUN mkdir /var/spool/postfix/pid/unix.russell
COPY start.sh /start.sh
EXPOSE 25 2580
CMD ["/start.sh"]
