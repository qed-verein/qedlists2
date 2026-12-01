FROM alpine:3.22
RUN apk add --no-cache postfix postfix-pcre
COPY main.cf /etc/postfix/main.cf
COPY any_domain.pcre virtual_alias.pcre /etc/postfix/
EXPOSE 25
CMD ["postfix", "start-fg"]
