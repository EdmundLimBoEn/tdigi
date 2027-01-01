# Desktop review for 0.1.0 alpha

These are unscaled captures of TDIGI running on Linux with WebKitGTK and Xvfb. The baseline comes from `4259086f1`. Both runs used isolated settings, null audio and a synthetic loopback receiver.

| 1440 × 900 | Before | After |
| --- | --- | --- |
| First launch | [Empty scope](before-idle.png) | [Receiver setup](after-idle.png) |
| Ctrl+, | [General settings](before-general.png) | [General settings](after-general.png) |
| Listening | [30 kHz span](before-listen-zoom.png) | [30 kHz span](after-listen-zoom.png) |

[Audio output](after-audio.png) opens directly from setup. [USB audio with an IC-705 preset](after-rig.png) shows the serial controls without opening a radio. At the 1024 × 680 minimum, [scrolling](after-scroll.png) keeps Stop TX and Apply settings visible. [Submitting ZZ99](after-error.png) leaves focus on My Grid and shows the validation error.

## Waterfall check

The Listen section of `scripts/smoke-ui.sh` sends wheel events in WebKit and calls the same pinch handler used by the Linux shell. The wheel target stays on the canvas as the pointer moves onto a label. The pinch starts on that label at 60% of the plot width and moves 30 pixels to the right. A separate wheel event zooms over the plot.

| Gesture | Listen frequency (Hz) | Visible range (Hz) | Frequency at 60% (Hz) | History rows |
| --- | ---: | ---: | ---: | ---: |
| Before wheel | 14,077,000 | 13,930,000–14,170,000 | 14,074,000 | 15 |
| Wheel on number | 14,077,100 | 13,930,000–14,170,000 | 14,074,000 | 15 |
| Pinch | 14,077,100 | 14,002,000–14,122,000 | 14,074,000 | 16 |
| Wheel over plot | 14,077,100 | 14,056,000–14,086,000 | 14,074,000 | 17 |

The screenshots show the subsequent pan and click. X11 mouse input also exercised marker and filter dragging. The observed audio peak changed from 0.0415 to 0.2657 after the filter moved. These observations exercise software input and a test audio sink. Physical trackpads, radio connections and audio devices remain unverified.
