# A login to the test sites. Its key is public, so never use it elsewhere.
# Its www-data has the same number as in the PHP images.
FROM ubuntu:24.04
RUN apt-get update >/dev/null && apt-get install -y --no-install-recommends openssh-server php8.3-cli php8.3-mysql >/dev/null \
  && printf '#!/bin/sh\nexec php /files/wp.phar "$@"\n' >/usr/local/bin/wp && chmod 755 /usr/local/bin/wp \
  && mkdir -p /run/sshd && usermod --shell /bin/sh www-data \
  && printf 'AuthorizedKeysFile /etc/ssh/wpkeep.pub\nPermitRootLogin yes\nUsePAM no\n' >/etc/ssh/sshd_config.d/wpkeep.conf
COPY ed25519.pub /etc/ssh/wpkeep.pub
CMD ["/usr/sbin/sshd", "-D", "-e"]
