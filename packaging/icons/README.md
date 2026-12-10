# Peri's icon

A raw peridot stone shaped like a play button, with a pebble beside its tip.

| File | What |
| --- | --- |
| `peri-dark.png` | The app icon: the stones on a charcoal rounded square, 1024 px. The default everywhere. |
| `peri-light.png` | The same on a white rounded square, 1024 px. Not used yet. |
| `peri-mark.png` | The stones alone on a transparent background, 1024 px, for the README or a website. |
| `hicolor/NxN/io.github.narwhai.Peri.png` | `peri-dark.png` at 16–512 px. The AppImage installs these; the 256 px one is built into the binary as the window icon (`src/main.rs`). |
| `make_icon.py` | Renders the 1024 px images. |

To change the icon, edit `make_icon.py` and render again (needs numpy, scipy and Pillow; the
output is the same on every run):

```sh
python3 make_icon.py peri-dark.png --bg dark
python3 make_icon.py peri-light.png --bg light
python3 make_icon.py peri-mark.png
for s in 16 32 48 64 128 256 512; do
  magick peri-dark.png -filter Lanczos -resize ${s}x$s -strip PNG32:hicolor/${s}x$s/io.github.narwhai.Peri.png
done
```
