# Relevantes E-Mail-Wissen

Diese Datei sammelt Spezialwissen über E-Mails (sowohl Spezifikation als auch typische Praxis), das relevant für die Implementierung ist.

## Sender-Authentifikation

### `From` ist immer eine unserer Adressen

- **Code:** `Mailinglist::address_from`, `decide` (`src/logic/mod.rs`), `src/sender/rewrite.rs`
- **Was/Wieso:** Wenn wir eine Mail mit dem originalen `From` weiterleiten, darf unser Server laut SPF nicht für diese Domain senden. Des Weiteren machen etwaige Änderungen an Headern eventuell die originale DKIM-Signatur kaputt. Mails von Domains mit strenger DMARC-Policy würden dann abgelehnt oder landen im Spam. Deshalb wird `From` auf eine Listen- oder Funktionsadresse umgeschrieben und der/die originale Absender:in woanders untergebracht (Displayname, `X-Original-From`, `Reply-To`).
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc7489 (DMARC)
  - https://www.rfc-editor.org/rfc/rfc7960 (DMARC und Mailinglisten, "indirect email flows")
  - https://www.rfc-editor.org/rfc/rfc7208 (SPF)
  - https://www.rfc-editor.org/rfc/rfc6376 (DKIM)
  - https://docs.mailman3.org/projects/mailman/en/latest/src/mailman/handlers/docs/dmarc-mitigations.html

### "Name via Liste" als Displayname

- **Code:** `QEDMailinglist::displayname` (`src/qeddb/mailinglist.rs`)
- **Was/Wieso:** Wir wollen, dass klar sichtbar ist, von wem die E-Mail kommt, auch wenn wir den `From`-Header umschreiben müssen. Das ist dasselbe Format, das Mailman benutzt, wenn es `From` wegen DMARC umschreibt. Der Name der Liste kommt aus `sender_display_name` in der qeddb, sonst ist es der Titel. Nur eine `-teilis`-Liste ohne eigenen Namen heißt wie die Orga-Liste (`wuerzburg27-orgas`), weil sie von deren Adresse aus sendet (`query_mailinglist` in `src/qeddb/queries.rs`).
- **Quellen:**
  - https://wiki.list.org/DEV/DMARC
  - https://mail.python.org/archives/list/mailman-developers@python.org/thread/L6MTNU7KQADOTRMGDWO6EOFNYZAAFGZY

### `X-Original-From`

- **Code:** `XOriginalFrom` (`src/sender/rewrite.rs`)
- **Was/Wieso:** Wir wollen den originalen `From`-Header für Nachverfolgbarkeit irgendwo verbatim stehen habe. Dieser Header ist nicht standardisiert, aber eine bei Mailinglistenprogrammen übliche Stelle dafür. Wir entfernen ein eventuell bestehendes `X-Original-From`, um Verwirrung zu vermeiden. Es gibt Bestrebungen, das zu standardisierten, allerdings bleiben wir mal bei einem `X-*`-Header solange das nicht klar ist. Der Header wird wie `From` als Adress-Header encodet: `lettre` encodet ihm unbekannte Header als freien Text, und dann verschlucken die Encoded Words bei Namen mit Umlauten und Anführungszeichen die Anführungszeichen (`=?utf-8?b?IkrDtnJn?= \"J\" …`), sodass Programme, die den Header als Adresse lesen, Unsinn anzeigen.
- **Quellen:**
  - https://wiki.ietf.org/group/dmarc/XOriginalFrom
  - https://www.ietf.org/archive/id/draft-vesely-dmarc-mlm-transform-09.html
  - https://www.python.org/pipermail/mailman-users/2014-May/077096.html

### Entfernen von `DKIM-Signature`

- **Code:** `is_dropped` (`src/sender/rewrite.rs`)
- **Was/Wieso:** `From` muss immer von der DKIM-Signatur abgedeckt sein, unser Umschreiben macht also jede originale Signatur kaputt. Für manche Filter ist eine kaputte Signatur schlimmer als gar keine. Unsere eigenen ausgehenden Mails zu signieren ist Aufgabe des MTA (passiert bei uns via rspamd milter in postfix).
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc6376 (Abschnitt 5.4: `From` muss signiert werden)

## Displaynamen und Adressen

### Originale Adresse im Displayname, `@` durch `[at]` ersetzt

- **Code:** `MailAddress::attribution_name` und `obfuscated` (`src/interface/address.rs`)
- **Was/Wieso:** Da `From` uns gehört, ist der Displayname der einzige allgemein sichtbare Hinweis darauf, wer die Mail geschrieben hat. Deshalb wird die echte Adresse angehängt, sonst könnte sich jede:r mit beliebiger Adresse z.B. als "Vorstand" ausgeben. Das `@` wird ersetzt, weil Filter (z.B. `NAME_EMAIL_DIFF` von SpamAssassin) und Mailprogramme eine zweite, abweichende Adresse in der `From`-Zeile als Phishing-Merkmal werten.
- **Quellen:**
  - https://learn.microsoft.com/en-us/archive/blogs/eopfieldnotes/combating-display-name-spoofing
  - https://learn.microsoft.com/en-gb/archive/blogs/tzink/where-email-authentication-falls-flat-at-stopping-phishing-impersonation-attacks-using-display-tricks
  - https://support.cpanel.net/hc/en-us/community/posts/19139043689751-Display-Name-Spoofing-Attack (erwähnt `NAME_EMAIL_DIFF`)

### Displaynamen werden nach 40 Zeichen abgeschnitten

- **Code:** `MAX_NAME_CHARS` (`src/interface/address.rs`)
- **Was/Wieso:** Mailprogramme, besonders auf Handys, zeigen oft nur den Anfang des Displaynamens an. Ein langer Name könnte die echte Adresse aus dem sichtbaren Bereich schieben.
- **Quellen:** die Quellen zum Display-Name-Spoofing oben, die darauf hinweisen, dass Handy-Apps nur den Displaynamen anzeigen.

### Encoding von Displaynamen

- **Code:** übernimmt `lettre` in `src/sender/rewrite.rs` (`to_mailbox`)
- **Was/Wieso:** Namen mit Nicht-ASCII-Zeichen (Umlaute) und Sonderzeichen (`"`, `,`, `(`) müssen in Headern encodet bzw. gequotet werden, und Encoded Words haben Längenbeschränkungen. Darum kümmert sich `lettre`.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc2047 (Encoded Words)
  - https://www.rfc-editor.org/rfc/rfc5322 (Abschnitt 3.4: Displaynamen, Quoting)

### Adressvergleiche ignorieren Groß-/Kleinschreibung

- **Code:** `impl PartialEq for MailAddress` (`src/interface/address.rs`)
- **Was/Wieso:** Domains unterscheiden nicht zwischen Groß- und Kleinschreibung. Local Parts dürfen das theoretisch, aber praktisch kein Mailserver tut das, und Leute tippen Adressen mal so, mal so.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitt 2.4)

### Subadressen (`liste+ident@…`)

- **Code:** `ListRecipient::parse` (`src/interface/recipient.rs`), `recipient_delimiter` in `test_setup/postfix/main.cf`
- **Was/Wieso:** Mit `recipient_delimiter = +` stellt postfix `liste+beliebig@…` in die Mailbox von `liste@…` zu, und die vollständige Adresse bleibt für uns sichtbar. Dovecot muss das Trennzeichen ebenfalls kennen, damit es beim Zustellen per LMTP die Mailbox von `liste@…` findet. `+` ist dort der Standard für `recipient_delimiter`. Alles nach dem ersten `+` ist die Ident. Adressen von Listen dürfen deshalb selbst kein `+` enthalten, sonst landen Mails (und Antworten an eine Ident) bei einer anderen Liste. `check_list` (`src/logic/mod.rs`) prüft das beim Laden, so eine Liste gilt als ungültig und wird gemeldet.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5233 (Subaddress-Erweiterung, `user+detail`)
  - https://www.postfix.org/postconf.5.html#recipient_delimiter

### Idents bestehen nur aus Kleinbuchstaben und Ziffern

- **Code:** `ALPHABET` in `src/idents/mod.rs`, `Ident::new` (`src/idents/ident.rs`) schreibt jede Ident klein
- **Was/Wieso:** Weil Local Parts in der Praxis ohne Groß-/Kleinschreibung behandelt werden (s.o.), können Programme die Schreibweise einer Antwortadresse ändern. Mit einem Alphabet ohne Großbuchstaben ist das egal.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitt 2.4)

### Local Parts haben höchstens 64 Zeichen

- **Code:** `MAX_LOCAL_PART_LENGTH` und `check_list` (`src/logic/mod.rs`), `App::lookup` (`src/app.rs`)
- **Was/Wieso:** `liste+ident` muss noch hineinpassen, sonst ist die Antwortadresse nicht benutzbar. Wir haben Kontrolle über die Listen-Adressen und können daher sichergehen, dass diese kurz genug sind. Bei Listen mit Antworten über Idents darf der Local Part der `From`-Adresse deshalb höchstens 51 Zeichen haben (64 - `+` - 12 Zeichen Ident). Eine zu lange Liste gilt beim Laden als ungültig und wird gemeldet (s.u.), statt jede Mail an sie einzeln abzulehnen.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitt 4.5.3.1.1)

## Eingehende Mails lesen

### Envelope-Absender:in und -Empfänger:in aus `Return-Path` und `Delivered-To`

- **Code:** `parse` und `envelope_text` (`src/incoming/mod.rs`)
- **Was/Wieso:** Wir lesen Mails aus dem Maildir und nicht per SMTP. Der Envelope ist deshalb nur noch in den Headern erhalten, die beim Zustellen hinzugefügt werden: `Return-Path` (das `MAIL FROM`) und `Delivered-To` (das `RCPT TO`, inklusive `+ident`). Nur die oberste Kopie ist von uns, ältere Kopien können von früheren Stationen stammen. Dovecots LMTP fügt `Delivered-To` nur hinzu, wenn eine Zustellung genau eine:n Empfänger:in hat, postfix muss Empfänger:innen also einzeln übergeben.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitt 4.4: `Return-Path` wird bei der finalen Zustellung hinzugefügt)
  - https://www.rfc-editor.org/rfc/rfc9228 (`Delivered-To`)
  - https://dovecot.org/list/dovecot/2012-April/082552.html (LMTP fügt `Delivered-To` nur bei einer:m einziger:n Empfänger:in hinzu)
  - https://manpages.debian.org/testing/postfix/smtp.8.en.html (`lmtp_destination_recipient_limit`)
  - `lmtp_destination_recipient_limit = 1` in `test_setup/postfix/main.cf`

### Mails mit mehreren `From`-Adressen oder -Headern werden abgelehnt

- **Code:** `ProcessingError::MultipleFrom` (`parse`, `src/incoming/mod.rs`)
- **Was/Wieso:** RFC 5322 erlaubt mehrere Autor:innen in `From`, dann gibt es aber keine:n eindeutige:n Absender:in, dem man die Mail zuordnen oder den man prüfen kann. DMARC überlässt solche Mails dem Ermessen des/der Empfängers:in, und sie sind ein typischer Spoofing-Trick. Mehr als einen `From`-Header erlaubt RFC 5322 gar nicht. Mit zwei Headern könnten rspamd und wir verschiedene prüfen: `mail-parser` liest den letzten. Dann könnte z.B. der erste (von einer Domain der Angreifer:in) DMARC bestehen, und wir würden den zweiten (die Adresse einer Orga) als authentifiziert ansehen.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5322 (Abschnitt 3.6.2)
  - https://www.rfc-editor.org/rfc/rfc7489 (Abschnitt 6.6.1)

### An welche Adresse Antworten gehen

- **Code:** `decide` und `Forward::add_ident` (`src/logic/mod.rs`), `handle_forward` (`src/handler/mod.rs`)
- **Was/Wieso:** Beim Antworten hat `Reply-To` Vorrang vor `From`. Es kann mehrere Adressen enthalten und von jeder:m gesetzt werden, kann Antworten also an jemand anderen als den sichtbaren Absender:innen schicken. Bei Listen mit Antworten über Idents benutzen wir `Reply-To` nur, wenn es genau eine Adresse enthält, und zeigen diese dann im Displayname an (`a [at] x -> b [at] y`).

  Bei weitergeleiteten Anfragen an solche Listen steht die Ident nicht nur im `From`, sondern auch im `To` (`vorstand+ident@…`), dort aber nur bei der Adresse der Liste selbst (`Forward::add_ident`). Andere Adressen gehören nicht uns, mit Ident wären sie unzustellbar. Mailprogramme schicken "Allen antworten" an `From` und `To`. Stünde im `To` die Liste ohne Ident, ginge die Antwort zusätzlich als neue Anfrage an die Liste, und alle anderen Mitglieder bekämen sie doppelt. So gehen "Antworten" und "Allen antworten" nur an die Ident. Wer intern diskutieren will, schreibt eine neue Mail an die Liste.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5322 (Abschnitte 3.6.2 und 3.6.3)

### Leerer Envelope-Absender (Bounces)

- **Code:** `parse` (`src/incoming/mod.rs`), `Forward::null_sender`
- **Was/Wieso:** Bounces und andere Zustellbenachrichtigungen haben den leeren Absender `Return-Path: <>`. Das ist kein fehlender Absender, sonst kämen Bounces an den Owner (`webmaster@`) nie an. Listen, an die jede:r schreiben darf, leiten sie weiter. Bei Listen mit `Access::Only` ist der `From` eines Bounces (z.B. `MAILER-DAEMON@…`) nicht erlaubt, sie werden also nicht angenommen.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitte 4.5.5 und 6.1)
  - https://www.rfc-editor.org/rfc/rfc3464 (Delivery Status Notifications)

### Wer schreiben darf: `Policy` statt einzelner Schalter

- **Code:** `Policy`, `Access`, `Unaccepted` (`src/interface/policy.rs`), `check_access` und `unaccepted` (`src/logic/mod.rs`), `QEDMailinglist::policy` (`src/qeddb/mailinglist.rs`)
- **Was/Wieso:** Eine Liste beschreibt, wer neue Mails schicken darf (`senders`), wer über eine Ident antworten darf (`repliers`, `None` heißt: die Liste unterstützt keine Antworten, Mails an eine Ident werden sofort abgelehnt; `Some(Access::nobody())` heißt dagegen: Antworten gibt es, aber jede wird nicht angenommen, also z.B. zur Moderation zurückgehalten), welcher Spam gefiltert wird (`spam`) und was mit nicht angenommenen Mails passiert (`unaccepted`: zur Moderation zurückhalten oder ablehnen). Authentifizierung ist dabei bewusst nicht einstellbar: `Access::Only` prüft immer die authentifizierte Adresse (s.u.), `Access::Everyone` schaut sie nie an. Eine Liste kann also keiner Adresse vertrauen, die gefälscht sein könnte, und Listen wie Vorstand oder webmaster, an die jede:r schreiben darf, verlieren keine Mails, nur weil der Mailserver der Absender:in falsch konfiguriert ist. Eine unmoderierte Liste (`moderation_state = never`) ist `senders: Everyone` mit `spam: Ignore`. Neue Mails hält sie also nie zurück. Nicht angenommen werden bei ihr nur Antworten über eine Ident von jemandem, der nicht antworten darf (keine Empfänger:in oder DMARC schlägt fehl). Die werden zur Moderation zurückgehalten (`unaccepted: Hold`) statt abgelehnt. Unabhängig von der Policy abgelehnt werden auf allen Listen Schleifen, automatische Antworten an eine Ident und Idents, die es nicht gibt, die zu einer anderen Liste gehören oder an eine Liste ohne Antworten gehen. Dadurch können die Moderator:innen checken ob das eventuell nur eine falsche genutzte Adresse war. Spam wird nie abgelehnt, weil auch legitime Mails leicht als Spam eingestuft werden: Unmoderierte Listen ignorieren ihn (`SpamPolicy::Ignore`), moderierte Listen filtern ihn (`SpamPolicy::FilterSpam`) und halten ihn damit zur Moderation zurück.

### Authentifiziert wird `From` über DMARC

- **Code:** `check_access` (`src/logic/mod.rs`), `CheckResults::dmarc_for` (`src/interface/spam.rs`)
- **Was/Wieso:** Bei `Access::Only` muss die `From`-Adresse erlaubt sein und DMARC muss `pass` ergeben. DMARC beweist, dass die Mail von der Domain in `From` kommt (über eine passende SPF- oder DKIM-Prüfung). Den Local Part kann keine dieser Prüfungen beweisen, dafür vertrauen wir dem Mailprovider des Mitglieds, dass er seine Nutzer:innen nur ihre eigenen Adressen verwenden lässt. Für die eigene Domain schicken nur Tools, die wir selbst kontrollieren. Den Envelope-Absender prüfen wir nicht:
  - Er wird den Empfänger:innen nicht gezeigt. Würden wir ihn prüfen, könnte ein erlaubtes Mitglied mit beliebigem `From` schreiben.
  - Er ist oft eine technische Adresse (Bounce-Adressen von Newsletter-Diensten, umgeschriebene Adressen bei Weiterleitungen).
  - SPF allein beweist weniger als DMARC: Ein SPF-Eintrag, der geteilte Server eines Hosters erlaubt, lässt auch dessen andere Kund:innen durch. Ein SPF-Pass mit derselben Domain wie `From` ist ohnehin schon ein DMARC-Pass, sofern die Domain einen DMARC-Eintrag hat. Wir gehen davon aus, dass alle Mailprovider unserer Mitglieder DMARC, DKIM und SPF richtig veröffentlichen. Wo das nicht stimmt, werden Mails von Mitgliedern auf moderierten Listen zurückgehalten. Das fällt dann im Hold-Ordner auf.

  Das DMARC-Ergebnis zählt nur, wenn es für die Domain unseres `From` gilt: rspamd schreibt die geprüfte Domain als `header.from=` dazu. Fehlt sie oder ist es eine andere, gilt die Mail als nicht authentifiziert (`AuthResult::None`). Sonst würden wir uns darauf verlassen, dass rspamd und `mail-parser` bei jedem (auch absichtlich kaputten) `From` dieselbe Adresse herauslesen.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc7489 (DMARC, Abschnitt 3.1: Alignment)
  - https://www.rfc-editor.org/rfc/rfc7208 (SPF)

### Ergebnisse der rspamd-Prüfungen (SPF, DMARC, Spam)

- **Code:** `src/incoming/rspamd.rs`
- **Was/Wieso:** Wir lesen `Authentication-Results`, `X-Rspamd-Action` und `X-Spam`, statt selbst zu prüfen. Das ist nur sicher, wenn rspamd Kopien dieser Header entfernt, die der Absender mitgeschickt hat, sonst könnte sich jede:r ein "pass" ausstellen. `X-Rspamd-Action` wird nur mit `extended_spam_headers` gesetzt. Ist `authserv_id` eingestellt, zählt nur ein `Authentication-Results` mit dieser authserv-id (der erste Teil vor dem `;`), also eines, das unser Server geschrieben hat. Andere gelten als nicht vorhanden (DMARC `none`). Das schützt zusätzlich, falls rspamd eine Kopie doch nicht entfernt. Ohne `authserv_id` wird der oberste gelesen und beim Start gewarnt. Nachsehen, welche authserv-id rspamd schreibt, kann man in einer zugestellten Mail auf dem Server.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc8601 (`Authentication-Results`, Abschnitt 5: Entfernen gefälschter Kopien)
  - https://docs.rspamd.com/modules/milter_headers (`X-Rspamd-Action`, `extended_spam_headers`, Entfernen alter `Authentication-Results`)

### Erkennen automatischer Mails (Auto-Replies, Abwesenheitsnotizen)

- **Code:** `is_automatic` (`src/incoming/mod.rs`)
- **Was/Wieso:** Automatische Mails an eine Antwortadresse (`liste+ident@…`) werden abgelehnt, damit die Abwesenheitsnotiz eines Listenmitglieds nicht an den originalen, oft externen Absender geht. Hier gibt es zwar Standards, aber es macht auch jeder anderes.
- **Quellen:**
  - `Auto-Submitted`:
    - https://www.rfc-editor.org/rfc/rfc3834.html
    - https://www.iana.org/assignments/auto-submitted-keywords
    - https://bugzilla.mozilla.org/show_bug.cgi?id=904458
  - `Precedence`:
    - https://www.rfc-editor.org/rfc/rfc3834.html (Abschnitt 3.1.8)
    - https://www.rfc-editor.org/rfc/rfc2076 (Abschnitt 3.9)
    - https://mail.python.org/pipermail/mailman-users/2009-June/066440.html
    - https://mail.python.org/pipermail/mailman-users/2009-June/066441.html
    - https://mail.python.org/pipermail/mailman-users/2009-June/066447.html
  - `X-Autoreply`:
    - https://developer.nylas.com/docs/cookbook/email/detect-auto-replies/
    - https://gitlab.com/gitlab-org/gitlab/-/merge_requests/18118
  - `X-Autorespond`:
    - https://developer.nylas.com/docs/cookbook/email/detect-auto-replies/
    - https://npmjs.com/package/is-autoreply
  - `X-Autogenerated`:
    - https://mail.python.org/pipermail/mailman-users/2009-June/066434.html
    - https://mail.python.org/pipermail/mailman-users/2009-June/066440.html

## Ausgehende Mails schreiben

### Header, die aus dem Original entfernt werden

- **Code:** `is_dropped` (`src/sender/rewrite.rs`)
- **Was/Wieso:**
  - `From`, `To`, `Cc`, `Bcc`, `Reply-To`, `Sender`: werden durch unsere Adressierung ersetzt.
  - `Return-Path`: wird bei der finalen Zustellung hinzugefügt und darf nicht mitgeschickt werden.
  - `Delivered-To`, `X-Original-To`: werden von postfix und dovecot beim Zustellen hinzugefügt. Postfix wertet ein vorhandenes `Delivered-To` mit der Adresse eines Empfängers als Schleife und bounct die Mail.
  - `DKIM-Signature`, `DomainKey-Signature`: durch unsere Änderungen kaputt (s.o.).
  - `List-*`, `Precedence`, `X-Auto-Response-Suppress`: werden durch unsere eigenen ersetzt. `X-Russell-List` bleibt, s.u.
  - `X-Russell-Control`: bleibt nur bei Weiterleitungen unserer eigenen Mails (s. Benachrichtigungen).
  - `Authentication-Results`, `ARC-*`, `X-Spam`, `X-Spam-*`, `X-Rspamd-*`: Ergebnisse der Prüfungen des Originals. Landet die Weiterleitung bei einer anderen unserer Listen, soll diese nicht die alten Ergebnisse lesen (z.B. ein `dmarc=pass`, das zum originalen `From` gehörte). ARC ist durch unsere Änderungen ohnehin kaputt.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitt 4.4: Absender sollen kein `Return-Path` mitschicken)
  - https://www.rfc-editor.org/rfc/rfc8601 (`Authentication-Results`)
  - https://www.rfc-editor.org/rfc/rfc8617 (ARC)
  - https://manpages.debian.org/unstable/postfix/local.8.en.html (Schleifenerkennung über `Delivered-To`)
  - https://www.rfc-editor.org/rfc/rfc9228

### Empfänger:innen sehen sich nicht gegenseitig

- **Code:** `Forward::recipients`, `Sender::forward` (`src/sender/mod.rs`)
- **Was/Wieso:** Empfänger:innen stehen nur im SMTP-Envelope, nie in einem Header. Genau darauf läuft `Bcc` hinaus. `To` zeigt die öffentliche Adresse der Liste, bei neuen Anfragen an Vorstand/Orgas die Adresse mit Ident (s.o.). Antworten über eine Ident haben die ursprüngliche Absender:in im `To`, an die sie auch zugestellt werden. Was in `To` steht, wird nicht zugestellt, zugestellt wird nur an die Envelope-Empfänger:innen. `send_text_mail` benutzt `bcc` von `lettre`, das ebenfalls nicht in die verschickte Mail geschrieben wird.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5322 (Abschnitt 3.6.3: `Bcc`)
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitte 2.3.1 und 3.3: Envelope vs. Header)

### Envelope-Absender ist der Listen-Owner

- **Code:** `Sender::forward` (`src/sender/mod.rs`)
- **Was/Wieso:** Bounces gehen an den Envelope-Absender (`MAIL FROM`), nicht an `From`. Mit dem Owner (`webmaster@`) als Envelope-Absender landen Bounces von Listenmails bei den Webmastern statt beim originalen Absender oder auf der Liste.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitte 3.3 und 4.5.5)
  - https://www.rfc-editor.org/rfc/rfc7960 (Abschnitt zu Mailinglisten)

### Bounces werden mit leerem Envelope-Absender weitergeleitet

- **Code:** `Forward::null_sender`, `Sender::forward` (`src/sender/mod.rs`)
- **Was/Wieso:** Kam eine Mail mit leerem Absender (ein Bounce), schicken wir auch die Weiterleitung mit `MAIL FROM:<>`. Schlägt die Zustellung der Weiterleitung fehl, entsteht so kein neuer Bounce an den Owner, der wieder weitergeleitet würde und wieder bouncen könnte (Bounce-Schleife). Das ist ein Grund, warum wir nur per SMTP versenden: Mit `sendmail` lässt `lettre` bei leerem Absender `-f` weg, und `sendmail` nimmt dann den aufrufenden Benutzer als Absender. Außerdem verrät `sendmail` nicht, ob ein Fehler vorübergehend ist.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitt 4.5.5: auf Mails mit leerem Absender werden keine Bounces geschickt)
  - https://cr.yp.to/proto/mailloops.txt

### `List-*`-Header

- **Code:** `new_headers` (`src/sender/rewrite.rs`), `Mailinglist::request_subject`
- **Was/Wieso:** Damit können Mailprogramme Listenfunktionen anbieten (Hilfe, Austragen, an die Liste antworten) und nach Listen filtern. Die `mailto:`-Links enthalten einen prozent-encodeten Betreff. Die Kennung in `List-Id` ist keine Adresse, sondern hat nach RFC2919 die Form `<label>.<namespace>` (ohne `@`). Die Kennung muss dauerhaft gleich bleiben, auch wenn sich die Adresse der Liste ändert, weil Filter der Empfänger:innen darauf aufbauen. Daher nehmen wir die ID der Liste (`Mailinglist::id`, in der qeddb die Datenbank-ID) als Label und die Domain der Listenadresse als Namespace, z.B. `<42.lists.qed-verein.de>` (`list_marker` in `src/logic/mod.rs`). Der lesbare Teil davor ist weiterhin der Local Part der Adresse in Großbuchstaben. `List-Id`, `List-Post` und die Betreffs der `mailto:`-Links nennen die öffentliche Adresse der Liste (`Mailinglist::public_address`), also bei Funktionsadressen `vorstand@qed-verein.de` statt der internen `vorstand@lists.qed-verein.de`. Die Betreffs (`Hilfe zu …`, `Eintragen in …`, `Austragen aus …`) kommen von der Liste (`Mailinglist::request_subject`), damit z.B. der CdE eigene Texte nehmen kann.

  Antworten über eine Ident (`Forward::reply`) bekommen keine `List-*`-Header, kein `Precedence: list` und kein `X-Auto-Response-Suppress`. Sie gehen meist an Externe und sollen wie eine normale Mail von der Adresse aussehen, nicht wie eine Listenmail: Sonst bietet z.B. Gmail an, sich aus `vorstand@` auszutragen, oder sortiert die Antwort als Listenmail ein. `X-Russell-List` (Schleifenerkennung) und `X-Original-From` bleiben.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc2369 (`List-Help`, `List-Subscribe`, `List-Unsubscribe`, `List-Post`, `List-Owner`)
  - https://www.rfc-editor.org/rfc/rfc2919 (`List-Id`)
  - https://www.rfc-editor.org/rfc/rfc6068 (`mailto:`-URLs und ihr Encoding)

### `Precedence: list` und `X-Auto-Response-Suppress: All`

- **Code:** `new_headers` (`src/sender/rewrite.rs`)
- **Was/Wieso:** Beide bitten Auto-Responder, nicht auf Listenmails zu antworten. Antworten über eine Ident bekommen keinen von beiden (s. `List-*`-Header): Eine Abwesenheitsnotiz des/der Externen ist dort nützlich (z.B. "bis zum 5. weg, wende dich an …"). Sie geht an die Adresse der Liste ohne Ident und wird wie jede andere neue Mail nach der Policy der Liste behandelt, auf einer unmoderierten Liste (`Access::Everyone`) wie dem Vorstand also weitergeleitet, auf einer moderierten zur Moderation zurückgehalten. Eine Schleife entsteht dabei nicht: Die weitergeleitete Mail ist eine normale Listenmail mit beiden Headern, und automatische Antworten darauf gehen an eine Ident und werden abgelehnt. `X-Auto-Response-Suppress: All` würde außerdem Zustellberichte (auch Unzustellbarkeitsberichte) unterdrücken. `Precedence` ist nicht standardisiert, wird aber von den meisten Respondern (auch Mailman) beachtet. `X-Auto-Response-Suppress` ist der Header von Microsoft für Exchange und Outlook.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc3834.html (Abschnitt 3.1.8)
  - https://www.rfc-editor.org/rfc/rfc2076 (Abschnitt 3.9)
  - https://docs.microsoft.com/en-us/openspecs/exchange_server_protocols/ms-oxcmail/e489ffaf-19ed-4285-96d9-c31c42cab17f
  - https://msdn.microsoft.com/en-us/library/ee219609
  - https://it.cornell.edu/outlook-web/technical-details-auto-reply-exceptions
  - https://www.jitbit.com/maxblog/18-detecting-outlook-autoreplyout-of-office-emails-and-x-auto-response-suppress-header (warum wir den Header nur setzen und nicht danach filtern)

### Loop-Erkennung mit `X-Russell-List`

- **Code:** `LIST_MARKER_HEADER` (`src/headers.rs`), gesetzt in `new_headers` (`src/sender/rewrite.rs`)
- **Was/Wieso:** Jede weitergeleitete Mail wird mit der Liste markiert, über die sie ging. Markierungen früherer Listen bleiben erhalten. Kommt sie zu einer Liste zurück, über die sie schon ging (z.B. wenn eine Liste Mitglied von sich selbst ist, oder A → B → A), wird sie abgelehnt. Als Markierung dient dieselbe Kennung wie in `List-Id` (`<id>.<domain>`, s.o.), verglichen ohne Groß-/Kleinschreibung. Die ID bleibt gleich, wenn sich die Adresse ändert, und die Domain hält Instanzen auseinander, deren Listen dieselben IDs haben (z.B. Test und Produktion). Mailman macht das Gleiche mit `X-BeenThere`. Die `Delivered-To`-Prüfung von postfix hilft hier nicht, weil wir diesen Header entfernen. Eine gefälschte Markierung kann nur dazu führen, dass die eigene Mail abgelehnt wird.
- **Quellen:**
  - https://www.python.org/pipermail/mailman-users/2016-July/081018.html (`X-BeenThere`)
  - https://cr.yp.to/proto/mailloops.txt

### Zeilenenden und fortlaufende Header

- **Code:** `split_headers`, `push_crlf`, `rewrite` (`src/sender/rewrite.rs`)
- **Was/Wieso:** Dovecot speichert Mails mit `\n`, beim Versand muss aber jede Zeile mit `\r\n` enden. Ein Header kann in Zeilen weitergehen, die mit Leerzeichen oder Tab beginnen. Beim Entfernen eines Headers müssen diese Fortsetzungszeilen also mit weg.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5322 (Abschnitt 2.1: CRLF; Abschnitt 2.2.3: Folding)
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitt 2.3.8)

## Maildir

### `new` auf Umbenennungen beobachten

- **Code:** `WatchMask::MOVED_TO` in `MailFolders::watch` (`src/watcher/mod.rs`), `src/scanner/mod.rs`
- **Was/Wieso:** Eine Mail wird zuerst nach `tmp` geschrieben und erst nach `new` umbenannt, wenn sie vollständig ist. Wir reagieren deshalb nur auf Umbenennungen nach `new` (`MOVED_TO`) und sehen nie halb geschriebene Mails. Nach der Bearbeitung werden Mails per Umbenennen nach `cur`, `hold`, `rejected` oder `failed` verschoben, was innerhalb eines Dateisystems atomar ist. Alle Ordner werden mit einer einzigen inotify-Instanz beobachtet, weil die Anzahl der Instanzen pro Benutzer:in begrenzt ist (oft auf 128), die der Watches dagegen kaum. Inotify kann Events verlieren, z.B. wenn seine Warteschlange überläuft. Deshalb werden jede Minute alle Mailboxen gescannt und der Maildir-Ordner neu gelistet (`App::rescan`, `watcher::list_mailboxes`), sodass auch eine Mailbox, deren Anlegen verloren ging, spätestens dann bearbeitet wird.
- **Quellen:**
  - https://cr.yp.to/proto/maildir.html
  - https://en.wikipedia.org/wiki/Maildir

### Info-Suffix beim Verschieben nach `cur`

- **Code:** `scanner::move_to` (`src/scanner/mod.rs`)
- **Was/Wieso:** Laut Maildir-Spezifikation bekommt eine Mail beim Verschieben nach `cur` ein Info-Suffix: `:2,` gefolgt von ihren Flags (z.B. `S` für gelesen). Wir hängen `:2,` ohne Flags an, außer der Name hat schon ein Info-Suffix. `hold`, `rejected` und `failed` sind keine Maildir-Ordner und bekommen deshalb kein Suffix.
- **Quellen:**
  - https://cr.yp.to/proto/maildir.html
  - https://en.wikipedia.org/wiki/Maildir

### Fehler beim Verarbeiten: wiederholen oder aufgeben

- **Code:** `HandleError::is_permanent`, `SendError::is_permanent`, `give_up` (`src/handler/mod.rs`, `src/sender/mod.rs`), `src/retry/mod.rs`, `App::scan` (`src/app.rs`)
- **Was/Wieso:** Bei einem Fehler bleibt eine Mail in `new` und wird später erneut versucht. Ohne Grenze würden Fehler, die ein neuer Versuch nicht behebt, endlos wiederholt. Deshalb:
  - **Dauerhafte Fehler** (Mail lässt sich nicht bauen, SMTP-Antwort `5xx`, ungültige Adresse in einem gespeicherten Original) verschieben die Mail sofort nach `failed`. Das ist ein eigener Ordner, damit "die Liste nimmt die Mail nicht an" (`rejected`) von "wir haben etwas kaputt gemacht" unterscheidbar bleibt.
  - **Vorübergehende Fehler** (SMTP `4xx`, Verbindungsfehler, Dateisystem, Datenbanken) werden mit wachsendem Abstand wiederholt (standardmäßig 1 Minute, verdoppelt bis höchstens 1 Stunde; einstellbar mit `retry_first_delay_secs` und `retry_max_delay_secs`). Neu ankommende Mails lösen deshalb keinen erneuten Versuch alter Mails aus. Die Wartezeiten liegen in der sqlite-Datenbank (`state_db`), damit ein Neustart, z.B. ein Deployment während das Relay ausgefallen ist, nicht alle Mails auf einmal erneut versucht. Ist eine Mail seit mehr als 3 Tagen (`retry_max_age_hours`) in `new`, wird sie ebenfalls nach `failed` verschoben. Gemessen wird ab der ctime der Datei (letzte Statusänderung), die unter Linux bei jeder Umbenennung aktualisiert wird, also beim Zustellen nach `new` oder beim Zurückschieben von Hand. Die mtime ginge nicht, weil `mv` sie erhält: Eine zurückgeschobene Mail wäre schon beim ersten vorübergehenden Fehler zu alt. Postfix macht das Gleiche mit seiner Queue (`maximal_queue_lifetime`).
  - **Ungültige oder abgelehnte Empfänger:innen** blockieren die Mail nicht für alle anderen. Adressen, die `lettre` nicht akzeptiert, werden übersprungen. Die Antwort des SMTP-Servers auf `RCPT TO` werten wir für jede Empfänger:in einzeln aus (s.u.): Wer angenommen wird, bekommt die Mail. Wer dauerhaft abgelehnt wird (`5xx`), wird gemeldet, sobald die Mail fertig ist. Wer vorübergehend abgelehnt wird (`4xx`), bekommt die Mail bei einem neuen Versuch. Lehnt der Server alle dauerhaft ab, landet die Mail in `failed`, weil dann eher bei uns etwas kaputt ist (z.B. Relaying verboten).
  - **Teilweise verschickt:** Große Listen gehen in Portionen raus (s.u.). Scheitert eine Portion oder lehnt der Server einzelne Empfänger:innen vorübergehend ab, nachdem andere die Mail schon haben, steht in der sqlite-Datenbank (`state_db`), wer sie schon hat und mit welcher Ident. Dauerhaft Abgelehnte stehen nicht darin: Sie werden mit den vorübergehend Abgelehnten erneut versucht, damit ein von Hand zurückgeschobener Versuch, z.B. nachdem das Relaying repariert ist, auch sie erreicht. Ein neuer Versuch, auch ein von Hand aus `failed` zurückgeschobener, schickt sie nur noch an die anderen, mit derselben Ident: Wer sie schon hat, antwortet an diese Ident, sie darf also nicht gelöscht oder ersetzt werden. Die Ident wird nur gelöscht, wenn noch niemand die Mail bekommen hat.
  - **Niemand zum Zustellen:** Eine Liste ohne Empfänger:innen verschiebt die Mail mit einer Warnung nach `cur`. Eine zurückgehaltene Mail ohne Moderator:innen landet trotzdem in `hold`. Ein neuer Versuch würde daran nichts ändern.
  - **Liste verschwindet oder wird ungültig:** Wird eine Liste, deren Mailbox schon bearbeitet wird, aus der qeddb gelöscht oder lässt sich nicht mehr laden, bleiben ihre Mails in `new`, falls sie repariert wird. Das wird einmal pro Programmstart gemeldet, und nach `retry_max_age_hours` landen die Mails wie andere auch in `failed`. Ist dagegen nur die Datenbank nicht erreichbar, warten die Mails ohne Frist: Ein Ausfall soll keine Mails kosten.
  - **Erneut versuchen:** Ist das Problem behoben, verschiebt man die Mail mit `mv` von `failed` zurück nach `new`. Der Watcher bemerkt die Umbenennung, die Mail wird komplett neu verarbeitet und hat wieder die vollen 3 Tage. Nicht mit `cp` direkt nach `new` kopieren: Das bemerkt erst der nächste Scan, und der könnte eine halb geschriebene Datei lesen (wenn kopieren, dann nach `tmp` und von dort mit `mv` nach `new`). Aus `hold` oder `rejected` geht das genauso, die Mail durchläuft dann aber die Policy erneut, eine zurückgehaltene Mail würde also wieder zurückgehalten und die Moderator:innen erneut benachrichtigt.
  - Schlägt nach erfolgreichem Senden das Verschieben fehl, wird die Mail beim nächsten Versuch erneut verschickt. Das nehmen wir in Kauf, weil eine Umbenennung innerhalb eines Dateisystems praktisch nie fehlschlägt. Die Benachrichtigung der Moderator:innen kommt bewusst vor dem Verschieben nach `hold`, damit sie wiederholt wird, wenn sie fehlschlägt.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitt 4.2.1: `4yz` vorübergehend, `5yz` dauerhaft; Abschnitt 4.5.4.1: Wiederholungen mit wachsendem Abstand, Aufgeben nach 4-5 Tagen)
  - https://www.postfix.org/postconf.5.html#maximal_queue_lifetime

### Benachrichtigungen statt nur Log-Einträge

- **Code:** `Notifier`, `Notification`, `MailNotifier` (`src/notify/mod.rs`), `give_up` (`src/handler/mod.rs`), `is_control_mail` (`src/incoming/mod.rs`), `QedListSource` (`src/qeddb/queries.rs`), `App::scan` und `App::register` (`src/app.rs`)
- **Was/Wieso:** Logs liest doch eh niemand, daher wollen wir über manche Probleme direkt informiert werden:
  - Mails, die in `failed` landen.
  - **Ungültige Adressen in der qeddb** werden schon beim Laden der Liste aussortiert und gemeldet, nicht erst beim Senden. Sonst käme mit jeder Mail der Liste eine Meldung. Gemeldet wird jede Adresse nur einmal, nicht einmal pro Liste. Welche Adressen schon gemeldet sind, steht in der sqlite-Datenbank (`state_db`). Geprüft wird mit derselben Prüfung, die `lettre` beim Senden macht (`sender::check_sendable`). `main.rs` gibt sie `QedListSource` mit, damit weder das Interface noch die qeddb vom Sender oder von `lettre` abhängen.
  - **Listen, die sich nicht laden lassen** (z.B. unbekannter Typ, ungültiger Titel, zu lange Adresse für Idents), werden einmal pro Programmstart gemeldet. Das ist Absicht: Anders als bei ungültigen Adressen wird das nicht gespeichert, damit eine kaputte Liste bei jedem Neustart wieder nervt, bis sie repariert ist. Ihre Mails bleiben in `new`, bis die Liste korrigiert ist (s.o.). Fehlt eine Liste in der qeddb ganz, wird nichts gemeldet, weil der Ordner auch vor der Liste angelegt werden kann. Verschwindet dagegen eine Liste, die schon bearbeitet wurde, wird das gemeldet.
  - **Schleifen:** Unsere eigenen Mails (Moderations- und andere Benachrichtigungen) tragen `X-Russell-Control`. Scheitert so eine Mail bei uns, z.B. auf der Owner-Liste, wird darüber nicht benachrichtigt, sonst entstünde die nächste solche Mail. Weil jede:r den Header setzen kann, zählt er nur, wenn der Envelope-Absender der Owner ist, den wir für alles benutzen, was wir verschicken. Sonst könnte jemand die Meldung über seine eigene gescheiterte Mail unterdrücken. Aus demselben Grund geben Weiterleitungen den Header nur bei unseren eigenen Mails weiter: Weil wir mit dem Owner als Envelope-Absender weiterleiten, sähe eine fremde Mail mit dem Header sonst auf der nächsten unserer Listen wie eine eigene aus. Bei unseren eigenen bleibt er, damit eine Benachrichtigung, die über die Owner-Liste an eine weitere Liste geht und dort scheitert, keine neue auslöst. Außerdem tragen sie `Auto-Submitted: auto-generated`, damit Auto-Responder nicht antworten.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc3834 (`Auto-Submitted`)

### Eine Mail nach der anderen

- **Code:** `App::run` und `App::scan` (`src/app.rs`)
- **Was/Wieso:** Alle Listen werden in einem Task bearbeitet, eine Mail nach der anderen. Das hält die Logik einfach (keine gleichzeitigen Zugriffe auf Zustand und Mailboxen) und reicht für die Mailmengen des QED bei weitem. Der Preis: Hängt der SMTP-Server, warten alle Listen, bis wir die Verbindung aufgeben (nach den Fristen aus RFC 5321: 5 Minuten pro Antwort, 10 nach dem Inhalt der Mail; `lettre` selbst wartet auf Antworten ewig). Danach greifen die Wiederholungen mit wachsendem Abstand (s.o.), sodass ein ausgefallener Server nicht jede Minute alle Mails aufhält.

### Eigene SMTP-Transaktion statt `lettre`s Transport

- **Code:** `src/sender/smtp.rs`, `Sender` (`src/sender/mod.rs`), `test_setup/postfix/main.cf`
- **Was/Wieso:** `lettre`s Transport (`send_raw` mit `allow_partial_recipients`) schickt die Mail an alle, die der Server annimmt, sagt aber nicht, wen er abgelehnt hat und ob vorübergehend: Das steht nur im Log. Eine vorübergehend abgelehnte Empfänger:in bekäme die Mail also nie. Deshalb führen wir die SMTP-Transaktion selbst über `lettre`s öffentliche Verbindung (`AsyncSmtpConnection`) und werten jede Antwort auf `RCPT TO` aus. Den Aufbau der Verbindung (TLS, Login) machen wir damit auch selbst. `smtp_url` versteht dieselben URLs wie `lettre`.

  Unser postfix sollte trotzdem erst annehmen und danach bouncen (`smtpd_reject_unlisted_recipient = no`): Der Bounce geht an den Owner und von dort an die Webmaster, mit genauer Adresse und Grund, und eine unbekannte Adresse hält so keine Mail auf. Bei Adressen anderer Domains passiert das ohnehin so, weil postfix erst nach der Annahme erfährt, dass es sie nicht gibt.
- **Quellen:**
  - https://www.rfc-editor.org/rfc/rfc5321 (Abschnitt 4.2.1: `4yz` vorübergehend, `5yz` dauerhaft; Abschnitt 4.5.3.2: Fristen)
  - https://www.postfix.org/postconf.5.html#smtpd_reject_unlisted_recipient

### SMTP über einen Unix-Socket

- **Code:** `Connector::Unix` (`src/sender/smtp.rs`), `smtp_socket` (`src/main.rs`), `test_setup/postfix/Dockerfile`
- **Was/Wieso:** Statt `smtp_url` kann `smtp_socket` gesetzt werden. Dann darf nur, wer an den Socket kommt, darüber Mails einliefern, und postfix muss `localhost` nicht über `mynetworks` vertrauen. Ohne TCP kommt der Dienst aber nur aus, wenn auch die qeddb über einen Socket erreichbar ist (`mysql://...?socket=...`).

  postfix bietet smtpd über einen Eintrag vom Typ `unix` in `master.cf` an, z.B. `russell/smtp unix n - n - - smtpd`. Der Name ist ein Pfad relativ zum Queue-Verzeichnis, mit `private` = `n` unter `public/`, also `/var/spool/postfix/public/russell/smtp`. Der Socket selbst hat immer Modus `0666`, wer zugreifen darf, regeln die Verzeichnisse darüber. Clients eines Unix-Sockets behandelt smtpd wie `127.0.0.1` mit Namen `localhost`, für `smtpd_relay_restrictions` und `mynetworks` zählen sie also als lokal. Will man das Relaying nur für diesen Socket erlauben, geht das mit `-o smtpd_relay_restrictions=permit,reject` am Eintrag.
- **Quellen:**
  - https://github.com/vdukhovni/postfix/blob/master/postfix/proto/master (Typ `unix`, Spalte `private`)
  - https://github.com/vdukhovni/postfix/blob/master/postfix/src/master/master_ent.c (Pfad aus Name und `private`)
  - https://github.com/vdukhovni/postfix/blob/master/postfix/src/util/unix_listen.c (Modus `0666`)
  - https://github.com/vdukhovni/postfix/blob/master/postfix/src/smtpd/smtpd_peer.c (`smtpd_peer_assume_local_client`)

### Versand in Portionen

- **Code:** `MAX_RECIPIENTS` und `Sender::forward` (`src/sender/mod.rs`), `ForwardProgress` (`src/state/progress.rs`), `handle_forward` (`src/handler/mod.rs`)
- **Was/Wieso:** SMTP-Server begrenzen die Empfänger:innen pro Mail (postfix: `smtpd_recipient_limit`, standardmäßig 1000) und lehnen die übrigen mit einem vorübergehenden Fehler (`452`) ab. Deshalb schicken wir sie in Portionen von höchstens 500 Empfänger:innen, deutlich unter der Grenze von postfix. Mailman macht das auch (`max_recipients`, dort standardmäßig 10). Jede Portion ist eine eigene SMTP-Transaktion mit derselben Mail.

  Was über die Grenze geht, lehnt postfix vorübergehend ab, und es würde wie andere vorübergehend Abgelehnte (s.o.) erst beim nächsten Versuch verschickt. Mit den Portionen kommt es gar nicht dazu.
- **Quellen:**
  - https://www.postfix.org/postconf.5.html#smtpd_recipient_limit
  - https://docs.mailman3.org/projects/mailman/en/latest/src/mailman/config/docs/config.html (`max_recipients` im Abschnitt `[mta]`)

## Offene Punkte

Beim Sammeln dieser Infos sind ein paar Dinge zur Verbesserung aufgefalle:

- **Kein One-Click-Austragen.** Gmail und Yahoo verlangen von Massenversendern (über 5000 Mails am Tag an Gmail) `List-Unsubscribe` mit einem HTTPS-Link plus `List-Unsubscribe-Post` (RFC 8058). Das ist deutlich mehr, als der QED verschickt, der CdE könnte aber dahin kommen?
  - https://www.rfc-editor.org/rfc/rfc8058
  - https://support.google.com/a/answer/81126
- **`Author` statt `X-Original-From`.** RFC 9057 definiert `Author` als standardisierten Header für den originalen Autor. Er ließe sich zusätzlich zu `X-Original-From` setzen. Der Status des RFCs ist aber etwas unklar. Ebenso verbietet der RFC den Author-Header zu modifizieren -> Der Sender kann den einfach setzen und lügen.
  - https://www.rfc-editor.org/rfc/rfc9057
