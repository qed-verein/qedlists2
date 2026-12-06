# Mailinglisten für den QED v2

Hier entsteht ein neues Setup für die QED-Mailinglisten.

## Konfiguration

Per Kommandozeile oder `config.toml` (Kommandozeile gewinnt). Eine Vorlage mit allen Optionen ist [`config.example.toml`](config.example.toml):

| Option          | Default                    | Bedeutung                                                              |
| --------------- | -------------------------- | ---------------------------------------------------------------------- |
| `maildir`       | (Pflicht)                  | Ordner mit den Mailboxen der Listen, erwartet `<maildir>/<local part>/new` |
| `database_url`  | `$DATABASE_URL`            | qeddb (MySQL)                                                          |
| `ident_db`      | `idents.sqlite`            | sqlite-Datei für die Originale, auf die geantwortet werden kann        |
| `smtp_host`     | `localhost`                | SMTP-Server zum Versenden                                              |
| `smtp_port`     | `25`                       | Port des SMTP-Servers                                                  |
| `owner_address` | `webmaster@<domain>`       | Envelope-Sender und Kontakt in den `List-*`-Headern                    |
| `domain`        | `qed-verein.de`            | Domain der Funktionsadressen (`vorstand@<domain>`)                     |
| `list_domain`   | `lists.<domain>`           | Domain, auf der die Listen Mails empfangen                             |
| `no_reply_address` | `no-reply@<domain>`     | Absender für Listen, auf die nicht geantwortet werden soll             |

Mailboxen werden automatisch gefunden: Alle Unterordner von `maildir` mit einem `new`-Ordner, auch solche, die erst später angelegt werden, werden einer Mailingliste mit passendem Titel in der qeddb zugeordnet. Andere Ordner werden ignoriert (und minütlich erneut geprüft, falls die Liste erst später in der DB angelegt wird). Ein Neustart beim Anlegen neuer Listen ist deshalb nicht nötig.

Mails, die nicht weitergeleitet werden, landen neben `new`/`cur` in `hold/` (Moderation nötig) bzw. `rejected/`.
Mails, die nicht gesendet werden konnten, bleiben in `new` und werden minütlich erneut versucht.

## Test-Setup

Um das besser testen zu können gibt es in `test_setup/` ein Docker-Setup mit postfix und dovecot. Genaueres dazu im [README dort](test_setup/README.md).
