# libsane with its drivers, for the tests that need it and for trying a scanner without
# installing anything. Build: docker build -t scanner-sane tools/sane
FROM ubuntu:26.04
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends libsane1 sane-airscan sane-utils python3 ca-certificates \
    && apt-get clean
