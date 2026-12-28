#!/bin/sh
set -eu
case "$1" in
  --version) mkfifo "$TDIGI_TEST_JS8_GATE"; echo 'tdigi-js8-text 2.2.0 protocol 2' ;;
  -h) echo 'Reads data from *.wav files. --js8 --sub-mode --syncStats' ;;
  -8)
    for wav do :; done
    case "$wav" in
      *120000.wav) echo '120000  12  0.0 1500 A  tYuMzodwMXfN         1   ' ;;
      *120006.wav) read -r go < "$TDIGI_TEST_JS8_GATE"
                   echo '120006  -5  0.0 1500 C  FIRST0000001         1   ' ;;
      *120012.wav) echo '120012  -5  0.0 1500 C  MIDDLE000001         0   ' ;;
      *120018.wav) echo '120018  -5  0.0 1500 C  LAST00000001         2   '
                   echo '120018  -5  0.0 1600 C  NEXT00000001         1   '
                   echo '<DecodeFinished> 2'; exit ;;
      *) exit 1 ;;
    esac
    echo '<DecodeFinished> 1' ;;
  *)
    message=$3
    if [ "$*" = "1 0 tYuMzodwMXfN" ]; then
      message='HELLO WORLD THIS IS A '
    fi
    printf '{"kind":4,"message":"%s","compound":"","from":"","to":"","command":"","extra":"","checksum":0,"cq":false}\n' "$message" ;;
esac
