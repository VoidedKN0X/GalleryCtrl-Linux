# Builds data/icons/com.vknxworks.GalleryCtrl.png from the Android launcher icon (Ctrl Island):
#   python3 -I scripts/make-icon.py <android>/app/src/main/res/ data/icons/com.vknxworks.GalleryCtrl.png
# The tile is ic_launcher_tile.xml (a blue vertical gradient from y=18 to y=90 of 108), the object is
# ic_launcher_object on top, cut to the visible 72 of the 108 layers and rounded like a launcher tile.
import sys
from PIL import Image, ImageDraw
res, out = sys.argv[1], sys.argv[2]
S = 4 * 256
top, bot = (0x60, 0xA5, 0xFA), (0xBF, 0xDB, 0xFE)
full = 108
vis0, vis = 18, 72
tile = Image.new('RGBA', (S, S))
d = ImageDraw.Draw(tile)
for y in range(S):
    yy = vis0 + vis * (y + 0.5) / S
    f = min(1, max(0, (yy - 18) / 72))
    d.line([(0, y), (S, y)], fill=tuple(round(top[i] + (bot[i] - top[i]) * f) for i in range(3)) + (255,))
obj = Image.open(res + 'mipmap-xxxhdpi/ic_launcher_object.webp').convert('RGBA')
k = obj.width / full
obj = obj.crop((round(vis0 * k), round(vis0 * k), round((vis0 + vis) * k), round((vis0 + vis) * k))).resize((S, S), Image.LANCZOS)
tile.alpha_composite(obj)
mask = Image.new('L', (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([0, 0, S - 1, S - 1], radius=58 * 4, fill=255)
tile.putalpha(mask)
tile.resize((256, 256), Image.LANCZOS).save(out)
