#!/usr/bin/env bash
# Port 22 is a usual server. Port 23 hangs up after one wrong login.
set -euo pipefail

cat >/etc/ssh/sshd_config <<'CONFIG'
PermitRootLogin yes
PasswordAuthentication yes
UsePAM yes
Subsystem sftp internal-sftp
Match User files
  ForceCommand internal-sftp
CONFIG
mkdir -p /run/sshd /run/mysqld && chown mysql /run/mysqld
mysqld_safe --skip-networking >/dev/null 2>&1 &
timeout 60 bash -c 'until mysqladmin ping >/dev/null 2>&1; do sleep 1; done'
/usr/sbin/sshd -p 23 -o MaxAuthTries=1 -o PidFile=none
exec /usr/sbin/sshd -D
