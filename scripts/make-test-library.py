#!/usr/bin/env python3
# Makes a synthetic photo library for the tests and for trying GalleryCtrl (no real photos):
#   python3 -I scripts/make-test-library.py <dir>
# Photos with EXIF (camera, lens, exposure, GPS, dates on today's date in earlier years), a burst of
# near-identical shots, PNGs, an animated GIF and WebP, and (with GStreamer's tools) two videos.
import sys, os, datetime, random, subprocess
from PIL import Image, ImageDraw
out = sys.argv[1]
random.seed(4)
def folder(n):
    p = os.path.join(out, n); os.makedirs(p, exist_ok=True); return p
def pic(w, h, seed, text):
    r = random.Random(seed)
    im = Image.new("RGB", (w, h), tuple(r.randrange(40, 220) for _ in range(3)))
    d = ImageDraw.Draw(im)
    for _ in range(12):
        x, y = r.randrange(w), r.randrange(h)
        d.ellipse([x, y, x + r.randrange(20, w // 2), y + r.randrange(20, h // 2)], fill=tuple(r.randrange(256) for _ in range(3)))
    d.text((20, 20), text, fill=(255, 255, 255))
    return im
def exif(dt, gps=False, offset=None):
    e = Image.Exif()
    e[0x010F] = "SynthCam"; e[0x0110] = "Model 1"
    ex = e.get_ifd(0x8769)
    ex[0x9003] = dt.strftime("%Y:%m:%d %H:%M:%S")
    ex[0x829D] = 1.8; ex[0x829A] = 1/120; ex[0x8827] = 100; ex[0x920A] = 5.4; ex[0xA434] = "Synth Lens 24mm"
    if offset: ex[0x9011] = offset
    if gps:
        g = e.get_ifd(0x8825)
        g[1] = "N"; g[2] = (50.0, 51.0, 0.0); g[3] = "E"; g[4] = (4.0, 21.0, 0.0)
    return e
today = datetime.date.today()
cam = folder("Camera")
for i in range(40):
    dt = datetime.datetime(2026, 11, 1, 10, 0) + datetime.timedelta(days=i // 3, hours=i)
    pic(1600, 1200, i, f"cam {i}").save(os.path.join(cam, f"IMG_{i:04d}.jpg"), exif=exif(dt, gps=(i == 0)))
for y, n in [(2023, 3), (2020, 2)]:
    for k in range(n):
        dt = datetime.datetime(y, today.month, min(today.day, 28), 9 + k, 0)
        pic(1200, 1600, 100 + y + k, f"{y}").save(os.path.join(cam, f"OLD_{y}_{k}.jpg"), exif=exif(dt, offset="+01:00"))
h = folder("Holiday")
base = pic(1600, 1200, 999, "beach")
for k in range(3):
    b = base.copy(); ImageDraw.Draw(b).point((k, k), fill=(0, 0, 0))
    b.resize((1600 - k * 200, 1200 - k * 150)).save(os.path.join(h, f"burst_{k}.jpg"), exif=exif(datetime.datetime(2025, 7, 1, 12, k)))
for k in range(8):
    pic(1080, 1920, 500 + k, f"hol {k}").save(os.path.join(h, f"view_{k}.png"))
a = folder("Animations")
frames = [pic(320, 240, 700 + k, f"frame {k}") for k in range(6)]
frames[0].save(os.path.join(a, "spin.gif"), save_all=True, append_images=frames[1:], duration=150, loop=0)
frames[0].save(os.path.join(a, "spin.webp"), save_all=True, append_images=frames[1:], duration=150, loop=0)
pic(640, 480, 800, "still webp").save(os.path.join(a, "still.webp"))
s = folder("Screenshots")
for k in range(5):
    pic(720, 1600, 900 + k, f"shot {k}").save(os.path.join(s, f"Screenshot_{k}.png"))
v = folder("Videos")
for pipeline in [
    f"videotestsrc num-buffers=150 ! video/x-raw,width=640,height=360,framerate=30/1 ! avenc_mpeg4 bitrate=800000 ! mp4mux ! filesink location={v}/clip.mp4",
    f"videotestsrc pattern=ball num-buffers=90 ! video/x-raw,width=480,height=360,framerate=30/1 ! vp8enc ! webmmux ! filesink location={v}/ball.webm",
]:
    subprocess.run(["gst-launch-1.0", "-q"] + pipeline.split(), check=False)
print("ok")
