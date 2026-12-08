"""Train a meaning classifier for one static model and write it in the layout
jargon-compose reads (crates/jargon-compose/src/meaning/head.rs).

1. Export vectors with the app's own code:
   cargo run --release -p jargon-compose --example meaning_train_data -- \
     MODEL_DIR eval/jargon/meaning-cases.json DATA_DIR
2. Train, report the held-back cases, and write the classifier:
   uv run --no-project --with numpy==1.26.4 --with scikit-learn==1.5.1 \
     python eval/jargon/meaning/train_head.py DATA_DIR OUT_FILE --threshold 0.4

The report scores the quantized classifier exactly as the app runs it. Only
the 'test' cases in meaning-cases.json are measured; never tune on
cases-holdout.json.
"""

import argparse
import json
import struct
from pathlib import Path

import numpy as np
from sklearn.linear_model import LogisticRegression

THRESHOLDS = (0.3, 0.4, 0.5, 0.6)


def load(data, name, count, dims):
    x = np.fromfile(data / name, dtype="<f4")
    return x.reshape(count, dims)


def quantize(coef):
    scale = np.abs(coef).max(axis=1) / 127.0
    scale[scale == 0] = 1.0
    q = np.clip(np.round(coef / scale[:, None]), -127, 127).astype(np.int8)
    return q, scale.astype(np.float32)


def probabilities(x, q, scale, bias):
    logits = bias[None, :] + (x @ q.T.astype(np.float32)) * scale[None, :]
    logits -= logits.max(axis=1, keepdims=True)
    e = np.exp(logits)
    return e / e.sum(axis=1, keepdims=True)


def report(meta, x, q, scale, bias):
    cues = len(meta["cues"])
    labels = np.array(meta["test_labels"])
    known = np.array(meta["test_known"])
    p = probabilities(x, q, scale, bias)[:, :cues]
    best = p.argmax(axis=1)
    top = p.max(axis=1)
    fire = labels != cues
    print(f"held-back paraphrases {fire.sum()}, held-back requests with no term {(~fire).sum()}")
    for th in THRESHOLDS:
        added = known & (top >= th)
        right = np.mean(added[fire] & (best[fire] == labels[fire]))
        wrong = np.mean(added[fire] & (best[fire] != labels[fire]))
        false_add = np.mean(added[~fire])
        print(
            f"  p>={th}: right term {right:.3f}  wrong term {wrong:.3f}  "
            f"term added where none belongs {false_add:.3f}"
        )


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("data", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--threshold", type=float, required=True)
    ap.add_argument("--c", type=float, default=30.0)
    args = ap.parse_args()
    meta = json.loads((args.data / "meta.json").read_text())
    dims, cues = meta["dims"], len(meta["cues"])
    y = np.array(meta["train_labels"])
    x = load(args.data, "train.f32", len(y), dims)
    keep = np.array(meta["train_known"])
    lr = LogisticRegression(C=args.c, max_iter=3000).fit(x[keep], y[keep])
    if list(lr.classes_) != list(range(cues + 1)):
        raise SystemExit("every cue and 'no term' needs training rows")
    q, scale = quantize(lr.coef_)
    bias = lr.intercept_.astype(np.float32)
    xt = load(args.data, "test.f32", len(meta["test_labels"]), dims)
    report(meta, xt, q, scale, bias)
    out = bytearray(b"JMH1")
    out += struct.pack("<II", meta["vocab_size"], dims)
    out += bytes.fromhex(meta["digest"])
    out += struct.pack("<fI", args.threshold, cues + 1)
    out += bias.astype("<f4").tobytes() + scale.astype("<f4").tobytes() + q.tobytes()
    args.out.write_bytes(bytes(out))
    print(f"wrote {args.out} ({len(out)} bytes, threshold {args.threshold})")


if __name__ == "__main__":
    main()
