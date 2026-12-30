# A server with OpenSSH and WordPress for the tests. Ubuntu 24.04 brings
# PHP 8.3, and 20.04 brings PHP 7.4. Never use this for anything else: its
# passwords and keys are public. Built by run.sh, which adds the downloads.
ARG UBUNTU
FROM ubuntu:${UBUNTU}
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      mariadb-server openssh-server php-cli php-mysql php-xml php-mbstring procps unzip
ARG WP_CLI
COPY wp-cli-${WP_CLI}.phar /usr/local/bin/wp
COPY wp-cli-2.8.1.phar /opt/old/wp
COPY wordpress.tar.gz ed25519.pub setup.sh start.sh restore.sh compare.sh /opt/
RUN chmod 755 /usr/local/bin/wp /opt/old/wp && bash /opt/setup.sh
CMD ["bash", "/opt/start.sh"]
