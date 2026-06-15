"""Download the user-provided Valorant gameplay VODs (<=1440p, 16:9) and sample
frames to <name>/frames/*.jpg for process_yt.py. Frames only are kept; the source
mp4 is deleted after extraction to save disk. Names yt7.. so they slot into the
existing pool naming (yt6 stays the held-out test; never add yt6 to train).
Run: python fetch_videos.py   (logs progress; safe to re-run, skips done videos)."""
import os, subprocess, glob, json

HERE = os.path.dirname(__file__)
FPS = "1/2"   # one frame every 2 seconds — plenty of digit diversity per match

VIDEOS = {
    "yt7":  "https://www.youtube.com/watch?v=jvppP4DEP4g",
    "yt8":  "https://www.youtube.com/watch?v=kC57408bupw",
    "yt9":  "https://www.youtube.com/watch?v=3ZADY7yqJ5o",
    "yt10": "https://www.youtube.com/watch?v=Vg2iVKHW-YA",
    "yt11": "https://www.youtube.com/watch?v=ISNX6Zww_DU",
    "yt12": "https://www.youtube.com/watch?v=5B98qSRSLZA",
}


def run(cmd):
    print("  $", " ".join(cmd[:3]), "...", flush=True)
    return subprocess.run(cmd, capture_output=True, text=True)


def probe_wh(path):
    r = run(["ffprobe", "-v", "error", "-select_streams", "v:0",
             "-show_entries", "stream=width,height", "-of", "json", path])
    try:
        s = json.loads(r.stdout)["streams"][0]
        return s["width"], s["height"]
    except Exception:
        return None, None


def main():
    for name, url in VIDEOS.items():
        d = os.path.join(HERE, name)
        fr = os.path.join(d, "frames")
        os.makedirs(fr, exist_ok=True)
        if glob.glob(os.path.join(fr, "*.jpg")):
            print(f"{name}: frames already present, skip", flush=True)
            continue
        print(f"\n=== {name}  {url} ===", flush=True)
        src = os.path.join(d, "source.mp4")
        if not os.path.exists(src):
            r = run(["yt-dlp", "-f",
                     "bv*[height<=1440][ext=mp4]+ba[ext=m4a]/bv*[height<=1440]+ba/b[height<=1440]",
                     "--merge-output-format", "mp4", "-o", src, url])
            if r.returncode != 0:
                print(f"{name}: yt-dlp FAILED\n{r.stderr[-500:]}", flush=True)
                continue
        w, h = probe_wh(src)
        ar = (w / h) if (w and h) else 0
        ar_ok = abs(ar - 16 / 9) < 0.02
        print(f"{name}: {w}x{h}  aspect={ar:.3f} {'16:9 OK' if ar_ok else 'NOT 16:9 -- ROIs may not align'}",
              flush=True)
        r = run(["ffmpeg", "-i", src, "-vf", f"fps={FPS}", "-q:v", "3",
                 os.path.join(fr, "%05d.jpg")])
        n = len(glob.glob(os.path.join(fr, "*.jpg")))
        print(f"{name}: extracted {n} frames", flush=True)
        if n and os.path.exists(src):
            os.remove(src)   # keep frames only
    print("\nDONE", flush=True)


if __name__ == "__main__":
    main()
