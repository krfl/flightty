#!/bin/sh
# Encode the soundtrack masters into the Ogg Vorbis files the game embeds.
#
# Put the masters in assets/music as "Track 1.wav", "Track 2.wav" and so on
# and run this from the repo root. Each one becomes assets/music/01.ogg,
# 02.ogg and so on. The masters themselves stay out of git.
#
# Needs oggenc from vorbis-tools (brew install vorbis-tools). Quality 3 is
# about 112 kbps, which is hard to tell from the master and around a
# fourteenth of the size of the WAV.
set -eu

QUALITY=3
cd "$(dirname "$0")/../assets/music"

found=0
for wav in Track\ *.wav; do
    [ -e "$wav" ] || continue
    n=${wav#Track }
    n=${n%.wav}
    out=$(printf '%02d.ogg' "$n")
    oggenc --quiet --quality "$QUALITY" --discard-comments --output "$out" "$wav"
    echo "$wav -> $out"
    found=1
done

if [ "$found" = 0 ]; then
    echo "No Track N.wav files in assets/music" >&2
    exit 1
fi
