# Two servers that only transfer files, as hosts without SSH offer them. Never
# use this for anything else: its password is public. Built by run.sh.
FROM ubuntu:24.04
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      openssh-server proftpd-core proftpd-mod-crypto
COPY setup.sh start.sh /opt/
RUN bash /opt/setup.sh
CMD ["bash", "/opt/start.sh"]
