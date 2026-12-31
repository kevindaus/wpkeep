#!/usr/bin/env bash
# Port 22 is OpenSSH and port 23 is ProFTPD. Both refuse every command.
set -euo pipefail

cat >/etc/ssh/sshd_config <<'CONFIG'
PasswordAuthentication yes
UsePAM yes
Subsystem sftp internal-sftp
ForceCommand internal-sftp
ChrootDirectory /srv/jail
AllowTcpForwarding no
CONFIG
cat >/etc/proftpd/proftpd.conf <<'CONFIG'
LoadModule mod_sftp.c
LoadModule mod_sftp_pam.c
ServerType standalone
ServerName "Test"
UseIPv6 off
User proftpd
Group nogroup
Port 23
RequireValidShell off
# ProFTPD 1.3.8 runs out of memory when it reads them in some containers.
FSOptions IgnoreExtendedAttributes
DefaultRoot /srv/jail
SFTPEngine on
SFTPHostKey /etc/ssh/ssh_host_ed25519_key
SFTPAuthMethods password
CONFIG
mkdir -p /run/sshd /run/proftpd
/usr/sbin/proftpd
exec /usr/sbin/sshd -D
