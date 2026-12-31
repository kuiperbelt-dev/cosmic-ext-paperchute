#!/bin/sh
# Stands in for `avahi-browse -rpt SERVICE`: the first made-up scanner announces itself as a
# printer that scans, the second as a feeder that reads both sides. Name it in SCANNER_MDNS_BROWSE.
case "$2" in
_uscan._tcp)
    printf '%s\n' '=;eth0;IPv4;Paper\032Mill\0323;_uscan._tcp;local;a.local;192.0.2.7;80;"is=platen,adf" "duplex=F" "UUID=1"' \
        '=;eth0;IPv4;Far\032Away\0321;_uscan._tcp;local;b.local;192.0.2.8;80;"is=adf" "duplex=T" "UUID=2"'
    ;;
_ipp._tcp)
    printf '%s\n' '=;eth0;IPv4;Paper\032Mill\0323;_ipp._tcp;local;a.local;192.0.2.7;631;"Scan=T" "UUID=1"'
    ;;
esac
