# Mailinglisten für den QED v2

Hier entsteht ein neues Setup für die QED-Mailinglisten.

## Konfiguration

Per Kommandozeile oder `config.toml` (Kommandozeile gewinnt, eine andere Datei mit `--config`). Eine fehlerhafte Datei oder unbekannte Optionen sind ein Fehler. Eine Vorlage mit allen Optionen ist [`config.example.toml`](config.example.toml):

| Option                   | Default               | Bedeutung                                                                                                                             |
| ------------------------ | --------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| `maildir`                | (Pflicht)             | Ordner mit den Mailboxen der Listen, erwartet `<maildir>/<Titel der Liste>/new`                                                       |
| `database_url`           | `$DATABASE_URL`       | qeddb (MySQL)                                                                                                                         |
| `state_db`               | `state.sqlite`        | sqlite-Datei für unseren Zustand: Originale, auf die geantwortet werden kann, ausstehende Wiederholungen und schon gemeldete Adressen |
| `smtp_url`               | `smtp://localhost:25` | SMTP-Server zum Versenden                                                                                                             |
| `authserv_id`            | (keine, Warnung)      | authserv-id, die rspamd in `Authentication-Results` schreibt. Nur diese Header zählen. Ohne sie zählt der oberste, egal von wem       |
| `owner_address`          | `webmaster@<domain>`  | Envelope-Sender und Kontakt in den `List-*`-Headern                                                                                   |
| `domain`                 | `qed-verein.de`       | Domain der Funktionsadressen (`vorstand@<domain>`)                                                                                    |
| `list_domain`            | `lists.<domain>`      | Domain, auf der die Listen Mails empfangen                                                                                            |
| `no_reply_address`       | `no-reply@<domain>`   | Absender für Listen, auf die nicht geantwortet werden soll                                                                            |
| `retry_first_delay_secs` | `60`                  | Wartezeit bis zum ersten erneuten Versuch nach einem vorübergehenden Fehler, verdoppelt sich mit jedem weiteren                       |
| `retry_max_delay_secs`   | `3600`                | Obergrenze für die Wartezeit                                                                                                          |
| `retry_max_age_hours`    | `72`                  | Nach dieser Zeit in `new` wird eine Mail, die weiter fehlschlägt, nach `failed/` verschoben                                           |

Mailboxen werden automatisch gefunden: Alle Unterordner von `maildir` mit einem `new`-Ordner, auch solche, die erst später angelegt werden, werden einer Mailingliste mit passendem Titel in der qeddb zugeordnet. Andere Ordner werden ignoriert (und minütlich erneut geprüft, falls die Liste erst später in der DB angelegt wird). Ein Neustart beim Anlegen neuer Listen ist deshalb nicht nötig. Listen, die es gibt, die sich aber nicht laden lassen (z.B. ein `participants`-Titel, der nicht auf `-teilis` endet, oder eine Vorstands-/Orga-Liste, deren Adresse zu lang ist, um noch eine Ident anzuhängen: höchstens 51 Zeichen vor dem `@`), werden an `owner_address` gemeldet. Das gilt auch für Listen, die erst während des Betriebs aus der qeddb verschwinden oder ungültig werden. Ihre Mails warten in `new` und landen nach `retry_max_age_hours` in `failed/`.

Mails, die nicht weitergeleitet werden, landen neben `new`/`cur` in `hold/` (Moderation nötig) bzw. `rejected/`.
Mails, die wegen eines vorübergehenden Fehlers (z.B. SMTP-Server nicht erreichbar) nicht gesendet werden konnten, bleiben in `new` und werden mit wachsendem Abstand erneut versucht (s. `retry_*`). Bei dauerhaften Fehlern oder nach `retry_max_age_hours` landen sie in `failed/` und es gibt eine Meldung an `owner_address`. Ist das Problem behoben, verschiebt man sie mit `mv` zurück nach `new`. Details in [Design.md](Design.md).

Alte `-teilnehmer`-Listen (Typ `participants_legacy`) verhalten sich wie die anderen Bestandslisten: Absender `no_reply_address`, `Reply-To` an den/die ursprüngliche:n Absender:in.

## Test-Setup

Um das besser testen zu können gibt es in `test_setup/` ein Docker-Setup mit postfix und dovecot. Genaueres dazu im [README dort](test_setup/README.md).

## Entwicklung

### Geheime Vorratskammer für Abfragen

Die Dateien in `.sqlx` sind notwendig für den Bau von `query!` Makros, wenn kein Zugriff auf die entsprechende Datenbank existiert. Wenn man etwas an diesen Makros ändert, sollte man danach die Dateien neu bauen lassen. Dazu muss:

- `sqlx-cli` installiert sein: `cargo install sqlx-cli`.
- Die Datenbank laufen, auf die sich die Makros bezieht.
- Die `database_url` entsprechend gesetzt sein (s.o.).

Dann lässt sich `cargo sqlx prepare` ausführen, was das die Dateien neu erstellt.
