#!/bin/sh
set -eu
case "$1" in
    -5) marker='+' ;;
    -8) marker='~' ;;
    *) exit 1 ;;
esac
for wav do :; done

# The final 10 ms are still in the USB filter at retune. Require 15 cycles
# of the 1500 Hz tone there, using the high byte of each little-endian sample.
tail -c 240 "$wav" | od -An -v -tu1 | awk '
    { for (i = 2; i <= NF; i += 2) {
        v = $i >= 128 ? $i - 256 : $i
        if (v > 32) high = 1
        if (v < -32 && high) { cycles++; high = 0 }
    } }
    END { exit (cycles != 15) }'

utc=${wav#*_}
printf '%s  24 -0.2 1500 %s  CQ W1XYZ FN42\n' "${utc%.wav}" "$marker"
echo '<DecodeFinished> 0 1 0'
