#!/bin/sh
set -eu
case "$*" in
    --version) echo 'tdigi-js8-text 2.2.0 protocol 2' ;;
    -h) echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats' ;;
    "-8 -b A "*120000.wav)
        echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1'
        echo '<DecodeFinished> 1' ;;
    "-8 -b C "*)
        for wav do :; done
        test "$(wc -c < "$wav")" -eq 144044
        utc=${wav#*_}
        printf '%s  12  0.0 1500 C  RETUNETAIL01         3\n' "${utc%.wav}"
        echo '<DecodeFinished> 1' ;;
    "1 0 tYuMzodwMXfN"|"3 2 RETUNETAIL01")
        if test "$1" = 1; then message='HELLO WORLD THIS IS A '; else message=TAIL; fi
        printf '{"kind":4,"message":"%s","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}\n' "$message" ;;
    *) exit 1 ;;
esac
