#!/bin/bash
# tools/nas-check.sh – Samba/NAS-Schlusstest auf einem Test-Server (als root, nach server/install-nas.sh).
# Aufruf: bash tools/nas-check.sh   (braucht smbclient; legt alles unter /srv/uf-test an und raeumt es wieder weg)
# Test-Container: NAS-Pruefung mit eigener Pruef-Instanz (:8081, Benutzer unforget, eigene Daten, Testkonten) – nicht das
# Konto des Nutzers auf :8080. Am Ende wird alles Testmaterial wieder entfernt.
# Ab 2026-11-30 verwaltet nur EINE Instanz Samba (/etc/samba/unforget.owner): auf einem Server, dessen Hauptinstanz
# schon Besitzer ist, wird diese Pruefinstanz abgewiesen. Nur auf einem eigenen Test-Container laufen lassen, dort
# vorher `unforget-nas release` und hinterher wieder release (die Hauptinstanz uebernimmt beim naechsten Speichern).
D=/var/lib/uf-nascheck
B=http://127.0.0.1:8081
T=/srv/uf-test
pkill -f "listen 0.0.0.0:8081" 2>/dev/null; sleep 1
rm -rf $D $T; mkdir -p $D; chown unforget $D
runuser -u unforget -- /opt/unforget/unforget-server --data $D --listen 0.0.0.0:8081 > /root/nascheck.log 2>&1 &
sleep 5
CODE=$(grep -o 'Einrichtungs-Code: [A-Z0-9]*' /root/nascheck.log | awk '{print $2}')
ok=0; bad=0
check() { if [ "$1" = 0 ]; then echo "OK     $2"; ok=$((ok+1)); else echo "FEHLER $2"; bad=$((bad+1)); fi; }
yes_() { "$@" >/dev/null 2>&1; echo $?; }
no_() { if "$@" >/dev/null 2>&1; then echo 1; else echo 0; fi; }
api() { curl -s -b /root/ck-$1 -H 'Content-Type: application/json' -d "$3" $B/api/$2; }
login() { curl -s -c /root/ck-$1 -d "user=$2&pass=$3" $B/login -o /dev/null -w '%{http_code}'; }
smb() { smbclient "//127.0.0.1/$1" -U "$2" -m SMB3 -c "$3" 2>&1; }

check $([ "$(curl -s -c /root/ck-admin -d "code=$CODE&user=Pruefer&pass=pruef-admin-1" $B/login -o /dev/null -w '%{http_code}')" = 303 ]; echo $?) "Einrichtung Verwalter"
A=$(api admin account '{"op":"create","user":"Anna Test","pass":"anna-pass-1","role":"member","sharePath":"/srv/uf-test/Anna"}')
AID=$(echo "$A" | sed -n 's/.*"created":\([0-9]*\).*/\1/p')
check $([ -n "$AID" ] && ! echo "$A" | grep -q '"samba"'; echo $?) "Konto Anna + eigene Freigabe ($A)"
BR=$(api admin account '{"op":"create","user":"Ben Test","pass":"ben-pass-1","role":"member","sharePath":"/srv/uf-test/Ben"}')
BID=$(echo "$BR" | sed -n 's/.*"created":\([0-9]*\).*/\1/p')
F=$(api admin nas '{"op":"save","name":"Familie Test","path":"/srv/uf-test/Familie","show":true}')
FID=$(echo "$F" | sed -n 's/.*"id":\([0-9]*\),"name":"Familie Test".*/\1/p')
api admin nas "{\"op\":\"right\",\"id\":$FID,\"account\":$AID,\"level\":2}" >/dev/null
R=$(api admin nas "{\"op\":\"right\",\"id\":$FID,\"account\":$BID,\"level\":1}")
check $(echo "$R" | grep -q '"samba"'; [ $? = 1 ]; echo $?) "Freigabe Familie + Rechte angewendet"
X=$(api admin nas '{"op":"save","name":"x]\n[global","path":"/srv/uf-test/x"}')
check $(echo "$X" | grep -q 'Name'; echo $?) "Freigabe-Name mit ] abgewiesen"
X=$(api admin nas '{"op":"save","name":"Etc","path":"/etc/samba"}')
check $(echo "$X" | grep -q 'unter /srv liegen'; echo $?) "Freigabe ausserhalb /srv abgewiesen ($X)"
X=$(api admin nas '{"op":"save","name":"Punkte","path":"/srv/../etc"}')
check $(echo "$X" | grep -q 'unter /srv liegen'; echo $?) "/srv/../etc abgewiesen"
mkdir -p $T; ln -sfn /etc $T/link
X=$(api admin nas '{"op":"save","name":"Link","path":"/srv/uf-test/link"}')
check $(echo "$X" | grep -q 'unter /srv liegen'; echo $?) "Verknuepfung nach /etc abgewiesen"
N=$(api admin account '{"op":"create","user":"Carl Test","pass":"carl-pass-1","role":"member","sharePath":"/home/carl"}')
check $(echo "$N" | grep -q 'unter /srv liegen' && ! api admin account '{"op":"list"}' | grep -q 'Carl Test'; echo $?) "Benutzer mit Ordner ausserhalb /srv: abgewiesen, kein Konto angelegt"
check $(api admin nas '{"op":"list"}' | grep -q '"srvOnly":true'; echo $?) "Oberflaeche kennt die /srv-Regel (srvOnly)"
grep -c "^\[" /etc/samba/unforget.conf
check $(testparm -sv 2>/dev/null | grep -qE 'server min protocol = SMB2(_10)?$'; echo $?) "testparm: mindestens SMB2"
check $(testparm -sv 2>/dev/null | grep -q 'map to guest = Never'; echo $?) "testparm: kein Gast"
# M12: keine Debian-Abschnitte, keine Drucker – im Explorer nur Unforget-Freigaben
check $(testparm -s 2>/dev/null | grep -qiE '^\[(homes|printers|print\$)\]'; [ $? = 1 ]; echo $?) "testparm: kein [homes]/[printers]/[print\$]"
check $(testparm -sv 2>/dev/null | grep -qE 'load printers = No$' && testparm -sv 2>/dev/null | grep -qE 'disable spoolss = Yes$'; echo $?) "testparm: keine Drucker"
check $(smbclient -L //127.0.0.1 -U 'anna-test%anna-pass-1' -m SMB3 2>/dev/null | grep -qiE '^[[:space:]]+(print\$|anna-test|homes|printers)[[:space:]]'; [ $? = 1 ]; echo $?) "Freigabeliste ohne print\$/Home"
pdbedit -L 2>/dev/null
check $(pdbedit -L 2>/dev/null | grep -q '^pruefer:'; echo $?) "Samba-Passwort des Verwalters beim Anmelden gesetzt"
check $(yes_ smb 'Anna Test' 'anna-test%anna-pass-1' 'put /etc/hostname neu.txt; ls') "Anna schreibt in Anna"
check $([ "$(stat -c %U $T/Anna/neu.txt)" = unforget ]; echo $?) "Datei gehoert unforget (force user)"
check $(yes_ smb 'Familie Test' 'anna-test%anna-pass-1' 'put /etc/hostname anna.txt') "Anna schreibt in Familie"
check $(yes_ smb 'Familie Test' 'ben-test%ben-pass-1' 'ls') "Ben liest Familie"
check $(smb 'Familie Test' 'ben-test%ben-pass-1' 'put /etc/hostname ben.txt' | grep -q 'NT_STATUS_ACCESS_DENIED'; echo $?) "Ben schreibt nicht in Familie"
check $(smb 'Anna Test' 'ben-test%ben-pass-1' 'ls' | grep -q 'NT_STATUS_ACCESS_DENIED'; echo $?) "Ben nicht in Anna"
check $(smb 'Anna Test' 'anna-test%falsch' 'ls' | grep -q 'NT_STATUS_LOGON_FAILURE'; echo $?) "falsches Passwort"
check $(no_ smbclient '//127.0.0.1/Anna Test' -N -c ls) "kein Gast"
check $(no_ smbclient '//127.0.0.1/Anna Test' -U 'anna-test%anna-pass-1' -m NT1 -c ls) "kein SMB1"
check $(yes_ smb 'Anna Test' 'anna-test%anna-pass-1' 'del neu.txt') "Anna loescht im Explorer"
check $([ -f $T/Anna/.unforget-papierkorb/neu.txt ]; echo $?) "geloescht -> Papierkorb der Freigabe (recycle)"
check $(smb 'Anna Test' 'anna-test%anna-pass-1' 'ls' | grep -qE '\.unforget-papierkorb +DH'; echo $?) "Papierkorb im Explorer versteckt (Attribut H)"
login anna 'Anna Test' anna-pass-1 >/dev/null
check $(api anna fm_trash_list '{}' | grep -q 'neu.txt'; echo $?) "Unforget zeigt den Explorer-Papierkorb"
U=$(curl -s -b /root/ck-anna -H 'Content-Type: application/octet-stream' --data-binary @/etc/os-release "$B/api/fs_upload?dir=/srv/uf-test/Anna&name=hochgeladen.txt")
check $(smb 'Anna Test' 'anna-test%anna-pass-1' 'ls' | grep -q hochgeladen.txt; echo $?) "Hochladen in Unforget, sichtbar im Explorer ($U)"
check $([ "$(stat -c %U $T/Anna/hochgeladen.txt)" = unforget ]; echo $?) "hochgeladene Datei gehoert unforget"
check $(api anna fm_list '{"path":"/srv/uf-test/Ben"}' | grep -q 'Kein Zugriff'; echo $?) "Anna in Unforget nicht in Ben"
check $(curl -s -b /root/ck-anna "$B/uf/fsget?p=/srv/uf-test/Ben/x" -o /dev/null -w '%{http_code}' | grep -q 403; echo $?) "Herunterladen fremder Datei: 403"
# Passwort aendern (Verwalter setzt zurueck): Samba folgt
api admin account "{\"op\":\"reset\",\"id\":$AID,\"pass\":\"anna-neu-2\"}" >/dev/null
check $(yes_ smb 'Anna Test' 'anna-test%anna-neu-2' 'ls') "neues Passwort gilt in Samba"
check $(smb 'Anna Test' 'anna-test%anna-pass-1' 'ls' | grep -q 'NT_STATUS_LOGON_FAILURE'; echo $?) "altes Passwort nicht mehr"
# sperren, entsperren, loeschen
api admin account "{\"op\":\"update\",\"id\":$BID,\"disabled\":true}" >/dev/null
check $(no_ smb 'Familie Test' 'ben-test%ben-pass-1' 'ls') "gesperrt: kein Zugriff"
api admin account "{\"op\":\"update\",\"id\":$BID,\"disabled\":false}" >/dev/null
check $(yes_ smb 'Familie Test' 'ben-test%ben-pass-1' 'ls') "entsperrt: wieder Zugriff"
api admin account "{\"op\":\"delete\",\"id\":$BID}" >/dev/null
check $(pdbedit -L 2>/dev/null | grep -q '^ben-test:'; [ $? = 1 ]; echo $?) "geloescht: kein Samba-Benutzer"
check $(getent passwd ben-test >/dev/null; [ $? = 2 ]; echo $?) "geloescht: kein Linux-Benutzer"
check $([ -d $T/Ben ]; echo $?) "geloescht: Dateien bleiben"
echo "wsdd: $(systemctl is-active wsdd 2>/dev/null || systemctl is-active wsdd2 2>/dev/null)"
echo "== $ok OK, $bad FEHLER"

# aufraeumen: Freigaben, Konten, Samba-Benutzer, Ordner, Pruef-Instanz
for id in $(api admin nas '{"op":"list"}' | grep -o '"id":[0-9]*,"name"' | grep -o '[0-9]*'); do api admin nas "{\"op\":\"delete\",\"id\":$id}" >/dev/null; done
api admin account "{\"op\":\"delete\",\"id\":$AID}" >/dev/null
/opt/unforget/unforget-nas user-delete pruefer >/dev/null
pkill -f "listen 0.0.0.0:8081"
rm -rf $D $T /root/ck-*
echo "aufgeraeumt: $(grep -c '^\[' /etc/samba/unforget.conf) Abschnitte in unforget.conf, Samba-Benutzer: $(pdbedit -L 2>/dev/null | wc -l)"
