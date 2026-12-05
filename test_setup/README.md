# Test-Setup für Mail-Server

## Aufbau

Das Setup lässt sich mit

```bash
docker compose up -d --build
```

starten. Dann ist verfügbar:

- SMTP (postfix, keine Authorisierung): `127.0.0.1:2525`
  - nimmt Mail für jede Domain an,
  - handlet + subaddressing
  - schreibt nicht-qed-Adressen auf `catchall.local` Domain um,
  - gibt alles für lokale Verteilung an dovecot weiter.
- IMAP (dovecot): `127.0.0.1:1143`
  - hat alle Nutzer, die unten gelistet sind,
  - Passwort ist jeweils `test`.
- Maildirs: `./mail/`
  - Besitzer: uid/gid `MAIL_UID`/`MAIL_GID` (default 1000, lässt sich via Environment-Variablen setzen, bspw. `MAIL_UID=$(id -u) MAIL_GID=$(id -g) docker compose up -d`).

Mapping von Empfänger-Domains:

| Emfpänger                                            | Maildir                         | IMAP Nutzer               |
| ---------------------------------------------------- | ------------------------------- | ------------------------- |
| `foo[+ext]@qed-verein.de`, `...@lists.qed-verein.de` | `mail/qed-verein.de/foo/`       | `foo@qed-verein.de`       |
| alles andere                                         | `mail/catchall.local/catchall/` | `catchall@catchall.local` |

## Maildir

Der Aufbau von `./mail/` entspricht dem [Maildir-Standard](https://en.wikipedia.org/wiki/Maildir). Kurz zusammen gefast:

- Jede Mailbox hat drei Verzeichnisse: `tmp`, `new`, `cur`.
- Wenn eine Mail ankommt, wird diese erst nach `tmp` geschrieben.
- Sobald sie vollständig ist, wird sie atomar nach `new` verschoben (dadurch können in `new` nie partielle Mails liegen)
- Wenn eine Mail gelesen wurde, wird sie von `new` nach `cur` verschoben.
  - Wenn man via IMAP auf eine Mailbox zugreift, macht dovecot das automatisch.

## Skripte

Mit dem Skript `sendmail.sh` kann einfach eine E-Mail an den postfix in docker geschickt werden (dieser sollte dafür schon laufen). Hier gibt man Header einfach zeilenweise an.

Mit dem Skript `list_mails.sh` wird eine Übersicht über alle Mails in `new/`-Ordnern erzeugt. Die Dateinamen sind im Normalfall wenig aussagekräftig, weswegen hier ein paar Header aus den Dateien geparset werden. Man kann eine Zahl `N` als Argument übergeben, dann werden nur Mails angezeigt, die in den letzten `N` Minuten verändert wurden.
