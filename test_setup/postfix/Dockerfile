FROM alpine:3.22
RUN apk add --no-cache postfix postfix-pcre
COPY main.cf /etc/postfix/main.cf
# SMTP on a Unix socket as well. The name is relative to the queue directory,
# private=n puts it under public/: /var/spool/postfix/public/russell/smtp.
# smtpd treats clients of a Unix socket as 127.0.0.1.
RUN echo 'russell/smtp unix n - n - - smtpd' >> /etc/postfix/master.cf
COPY any_domain.pcre /etc/postfix/
COPY start.sh /start.sh
EXPOSE 25 2580
CMD ["/start.sh"]
