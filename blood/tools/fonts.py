"""Makes the figures faces: Figtree with its equal-width digits in place of the usual ones, because
Blood cannot ask for a font feature on Windows. Under the same license as Figtree. Needs fonttools."""
import pathlib
from fontTools.ttLib import TTFont

root = pathlib.Path(__file__).resolve().parents[2]
for weight in ("Regular", "Medium", "SemiBold"):
    font = TTFont(root / f"assets/fonts/Figtree-{weight}.ttf")
    gsub = font["GSUB"].table
    lookups = {i for f in gsub.FeatureList.FeatureRecord if f.FeatureTag == "tnum" for i in f.Feature.LookupListIndex}
    swap = {}
    for i in lookups:
        for sub in gsub.LookupList.Lookup[i].SubTable:
            swap |= getattr(sub, "ExtSubTable", sub).mapping
    for table in font["cmap"].tables:
        for code, glyph in list(table.cmap.items()):
            table.cmap[code] = swap.get(glyph, glyph)
    for record in font["name"].names:
        if record.nameID in (1, 3, 4, 6, 16):
            record.string = record.toUnicode().replace("Figtree", "Usage Figures" if record.nameID != 6 else "UsageFigures")
    font.save(root / f"blood/app/native/assets/Figures-{weight}.ttf")
    print(weight, {g: w for g, w in swap.items() if g in ("zero", "one")})
