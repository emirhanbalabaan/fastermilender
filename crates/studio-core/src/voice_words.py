"""Word timings for a processed voiceover.

Usage: python voice_words.py voice.wav [script.txt]
Prints one JSON object: {"words": [{"w","s","e"}], "differences": [...]}.
When a script is given its spelling wins and every audible difference is reported.
"""
import difflib
import json
import re
import subprocess
import sys

import numpy as np
from faster_whisper import WhisperModel


def norm(text):
    return re.sub(r"[^a-z0-9]", "", text.lower())


def transcribe(path):
    raw = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", path, "-ac", "1", "-ar", "16000", "-f", "f32le", "-"],
        capture_output=True, check=True,
    ).stdout
    try:
        model = WhisperModel("small.en", device="cpu", compute_type="int8", local_files_only=True)
    except Exception:
        model = WhisperModel("small.en", device="cpu", compute_type="int8")
    segments, _ = model.transcribe(
        np.frombuffer(raw, dtype=np.float32), word_timestamps=True, language="en", beam_size=5
    )
    return [
        {"w": w.word.strip(), "s": round(w.start, 3), "e": round(w.end, 3)}
        for s in segments for w in s.words if norm(w.word)
    ]


def spread(words, start, end):
    """Shares a time span between words in proportion to their length."""
    total = sum(len(norm(w)) + 1 for w in words)
    out, t = [], start
    for w in words:
        d = (end - start) * (len(norm(w)) + 1) / total
        out.append({"w": w, "s": round(t, 3), "e": round(t + d, 3)})
        t += d
    return out


def align(heard, script):
    target = [w for w in re.split(r"[\s\u2014\u2013]+", script) if norm(w)]
    matcher = difflib.SequenceMatcher(
        a=[norm(h["w"]) for h in heard], b=[norm(w) for w in target], autojunk=False
    )
    out, diffs = [], []
    for op, a0, a1, b0, b1 in matcher.get_opcodes():
        h, w = heard[a0:a1], target[b0:b1]
        if op == "equal" or (op == "replace" and len(h) == len(w)):
            out += [{"w": y, "s": x["s"], "e": x["e"]} for x, y in zip(h, w)]
        elif op == "replace":
            out += spread(w, h[0]["s"], h[-1]["e"])
        elif op == "delete":
            if out:
                out[-1]["e"] = h[-1]["e"]
        else:
            # Script words nobody heard: squeeze them into the gap so the caption still shows them.
            start = out[-1]["e"] if out else 0.0
            end = heard[a0]["s"] if a0 < len(heard) else start + 0.2 * len(w)
            if end - start < 0.12 * len(w) and out:
                start = max(out[-1]["s"] + 0.08, end - 0.12 * len(w))
                out[-1]["e"] = round(start, 3)
            out += spread(w, start, max(end, start + 0.05 * len(w)))
        said, wrote = " ".join(x["w"] for x in h), " ".join(w)
        if op != "equal" and norm(said) != norm(wrote):
            at = h[0]["s"] if h else (heard[a0]["s"] if a0 < len(heard) else heard[-1]["e"])
            diffs.append({"at": at, "script": wrote, "heard": said})
    return out, diffs


def main():
    words, diffs = transcribe(sys.argv[1]), []
    if len(sys.argv) > 2 and words:
        with open(sys.argv[2], encoding="utf-8") as f:
            words, diffs = align(words, f.read())
    sys.stdout.write(json.dumps({"words": words, "differences": diffs}))


main()
