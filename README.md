# Mailinglisten für den QED v2

Hier entsteht ein neues Setup für die QED-Mailinglisten.

## Konfiguration

Per Kommandozeile oder `config.toml` (Kommandozeile gewinnt, eine andere Datei mit `--config`). Eine fehlerhafte Datei oder unbekannte Optionen sind ein Fehler. Eine Vorlage mit allen Optionen ist [`config.example.toml`](config.example.toml):

| Option             | Default               | Bedeutung                                                                                                                                                 |
| ------------------ | --------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `maildir`          | (Pflicht)             | Ordner mit den Mailboxen der Listen, erwartet `<maildir>/<local part>/new`                                                                                |
| `database_url`     | `$DATABASE_URL`       | qeddb (MySQL)                                                                                                                                             |
| `state_db`         | `state.sqlite`        | sqlite-Datei für unseren Zustand: Originale, auf die geantwortet werden kann, ausstehende Wiederholungen und schon gemeldete Adressen (früher `ident_db`) |
| `transport`        | `smtp`                | Versandweg: `smtp` (an `smtp_url`) oder `sendmail` (lokales Binary)                                                                                       |
| `smtp_url`         | `smtp://localhost:25` | SMTP-Server zum Versenden, falls `transport = "smtp"`                                                                                                     |
| `owner_address`    | `webmaster@<domain>`  | Envelope-Sender und Kontakt in den `List-*`-Headern                                                                                                       |
| `domain`           | `qed-verein.de`       | Domain der Funktionsadressen (`vorstand@<domain>`)                                                                                                        |
| `list_domain`      | `lists.<domain>`      | Domain, auf der die Listen Mails empfangen                                                                                                                |
| `no_reply_address` | `no-reply@<domain>`   | Absender für Listen, auf die nicht geantwortet werden soll                                                                                                |

Mailboxen werden automatisch gefunden: Alle Unterordner von `maildir` mit einem `new`-Ordner, auch solche, die erst später angelegt werden, werden einer Mailingliste mit passendem Titel in der qeddb zugeordnet. Andere Ordner werden ignoriert (und minütlich erneut geprüft, falls die Liste erst später in der DB angelegt wird). Ein Neustart beim Anlegen neuer Listen ist deshalb nicht nötig.

Mails, die nicht weitergeleitet werden, landen neben `new`/`cur` in `hold/` (Moderation nötig) bzw. `rejected/`.
Mails, die nicht gesendet werden konnten, bleiben in `new` und werden minütlich erneut versucht.

## Test-Setup

Um das besser testen zu können gibt es in `test_setup/` ein Docker-Setup mit postfix und dovecot. Genaueres dazu im [README dort](test_setup/README.md).

## Entwicklung

### Geheime Vorratskammer für Abfragen

Die Dateien in `.sqlx` sind notwendig für den Bau von `query!` Makros, wenn kein Zugriff auf die entsprechende Datenbank existiert. Wenn man etwas an diesen Makros ändert, sollte man danach die Dateien neu bauen lassen. Dazu muss:

- `sqlx-cli` installiert sein: `cargo install sqlx-cli`.
- Die Datenbank laufen, auf die sich die Makros bezieht.
- Die `database_url` entsprechend gesetzt sein (s.o.).

Dann lässt sich `cargo sqlx prepare` ausführen, was das die Dateien neu erstellt.
