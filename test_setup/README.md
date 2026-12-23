# Test-Setup für Mail-Server

## Aufbau

Das Setup lässt sich mit

```bash
docker compose up -d --build
```

starten. Dann ist verfügbar:

- SMTP (postfix, keine Authorisierung): `127.0.0.1:2525` (`QEDLISTS_TEST_SMTP_PORT`)
  - nimmt Mail für jede Domain an,
  - handlet + subaddressing
  - gibt jeder Adresse ein eigenes Postfach (siehe unten),
  - gibt alles für lokale Verteilung an dovecot weiter.
- SMTP auf einem Unix-Socket: `./smtp-socket/smtp`, sonst wie oben.
  - Nur unter Linux: Mit Docker Desktop unter macOS kommen Unix-Sockets über Bind-Mounts nicht beim Host an.
- Mail-Queue (postfix): `127.0.0.1:2580` (`QEDLISTS_TEST_QUEUE_PORT`)
  - schickt bei jeder Verbindung die aktuelle Queue (`postqueue -j`) und schließt sie dann.
- IMAP (dovecot): `127.0.0.1:1143` (`QEDLISTS_TEST_IMAP_PORT`)
  - hat alle Nutzer, die unten gelistet sind,
  - Passwort ist jeweils `test`.
- Maildirs: `./mail/`
  - Besitzer: uid/gid `MAIL_UID`/`MAIL_GID` (default 1000, lässt sich via Environment-Variablen setzen, bspw. `MAIL_UID=$(id -u) MAIL_GID=$(id -g) docker compose up -d`).
- qeddb (MariaDB): `mysql://qedlists:test@127.0.0.1:3307/qeddb` (`QEDLISTS_TEST_DB_PORT`)
  - enthält nur die Tabellen `mailinglists` und `all_subscriptions` (in der echten qeddb ein View), mit denselben Typen wie dort, siehe `qeddb/01-schema.sql`,
  - und ein paar Listen zum Ausprobieren (`qeddb/02-fixtures.sql`),
  - liegt im RAM: Nach jedem Neustart des Containers sind nur noch die Fixtures da.

Jede Adresse bekommt ihr eigenes Postfach, egal welche Domain:

| Empfänger              | Maildir                | IMAP Nutzer      |
| ---------------------- | ---------------------- | ---------------- |
| `foo[+ext]@domain.tld` | `mail/domain.tld/foo/` | `foo@domain.tld` |

Die Tests benutzen für private Adressen `example.org` und nur für QED-Adressen wie `webmaster@qed-verein.de` die QED-Domain `qed-verein.de`.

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

## End-to-End-Tests

Die Tests in `tests/e2e/` brauchen dieses Setup. Sie sind deshalb ein eigenes Test-Target `e2e`, das ein normales `cargo test` nicht ausführt:

```bash
(cd test_setup && docker compose up -d --build)
cargo test --test e2e
```

`spec_scenarios.rs` prüft das spezifizierte Verhalten, `end_to_end.rs` den Rest.

Jeder Test

- legt eigene Listen in der qeddb an, benannt nach einem eindeutigen Token,
- startet das Binary mit eigenem Maildir und eigener State-Datenbank in einem temporären Ordner,
- legt die eingehende Mail selbst in `new` der Liste, so wie dovecot es täte (inklusive `Return-Path`, `Delivered-To` und `Authentication-Results`, weil es kein rspamd gibt),
- und wartet, bis die weitergeleiteten Mails über postfix und dovecot in `mail/qed-verein.de/<name>/` ankommen. Empfänger:innen haben das Token als `+`-Erweiterung, deshalb kommen sich parallele Tests nicht in die Quere.
- Um zu prüfen, dass eine Mail _nicht_ ankommt, wartet er, bis das Binary alle Mails aus `new` verarbeitet hat und postfix nichts mehr für die Adresse in der Queue hat. Danach ist das Postfach endgültig.

Schlägt ein Test fehl, enthält die Meldung das Log des Binaries, und der temporäre Ordner bleibt liegen. Sind die Ports lokal schon belegt, lassen sie sich mit den Umgebungsvariablen in Klammern oben ändern. Die Tests lesen dieselben Variablen, deshalb müssen sie für `docker compose` und `cargo test` gleich gesetzt sein, z.B.:

```bash
export QEDLISTS_TEST_SMTP_PORT=2526 QEDLISTS_TEST_DB_PORT=3308
(cd test_setup && docker compose up -d)
cargo test --test e2e
```

Eine `test_setup/.env`-Datei liest nur `docker compose`, nicht die Tests.

Auf langsamen Rechnern (z.B. in der CI) kann man mit `QEDLISTS_TEST_TIMEOUT_SECS` (default 5) einstellen, wie lange ein Test höchstens auf eine Mail wartet.

`docker compose up -d --wait` wartet, bis alle Container bereit sind (siehe die `healthcheck`s), danach kann man die Tests direkt starten.
