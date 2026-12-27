"""Draws the app's icons as 96 x 96 masks into app/native/assets/icons.bin, in the order of
`Icon` in app/icons.blood. Run it after changing an icon. Needs cairosvg and pillow."""
import io, pathlib, re, sys
import cairosvg
from PIL import Image

root = pathlib.Path(__file__).resolve().parents[2]
shapes = dict(re.findall(r'"([a-z-]+)" =>\s*\{?\s*"(<[^"]+>)"', (root / "src/ui/theme.rs").read_text()))
order = "codex claude cursor kiro antigravity opencode back refresh activity settings chevron chevron-up arrow export search close reset sort-down sort-up check".split()
shapes["check"] = "<path d='m5 12.5 4.5 4.5L19 7.5'/>"
out = b""
for name in order:
    file = root / f"assets/providers/{name}.svg"
    svg = file.read_bytes() if file.exists() else (
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='none' stroke='white' stroke-width='1.7' "
        f"stroke-linecap='round' stroke-linejoin='round'>{shapes[name]}</svg>").encode()
    png = cairosvg.svg2png(bytestring=svg, output_width=96, output_height=96)
    image = Image.open(io.BytesIO(png)).convert("RGBA")
    out += image.getchannel("A").tobytes()
(root / "blood/app/native/assets/icons.bin").write_bytes(out)
print(len(order), "icons")
