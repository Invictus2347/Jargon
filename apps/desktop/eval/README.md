# Rewrite evaluation

Tools for measuring how the rewrite pipeline treats meaning. Everything here runs locally against a loopback model server; nothing calls a remote provider, captures a screen or records audio. The corpus is synthetic and authoring it is not domain-expert approval.

- `evaluate.py`, `corpus/`, `runner/`: the semantic corpus, a Rust runner that drives the production compiler and local endpoint, and blind human-rating tools.
- `jargon/`: a smaller machine-check harness for the installed bundled rewrite model.
- `vision/`: a synthetic screenshot corpus and offline rating pipeline; see [vision/README.md](vision/README.md).

## Semantic corpus

`corpus/semantic-v1.json` holds 304 synthetic cases in 40 families: 40 seed cases, 240 authored cases and 24 reply cases. Ten families (76 cases) are held out. Categories overlap: 71 ambiguity, 80 restraint, 50 number/negation/unit, 50 adversarial, 40 collision, 20 short-request and 10 already-good cases. The matrix expands every case across three levels (low, medium, high) and six perspectives (auto, software engineer, founder, web designer, marketer, physician): 18 settings combinations and 5,472 case/settings cells per arm.

`corpus/freeze-v1.json` binds the corpus and its original inputs by SHA-256. `freeze_corpus.py` is the authoring tool that writes it; a changed corpus needs a new revision, not a refreshed freeze.

From the repository root:

```sh
python3 apps/desktop/eval/evaluate.py validate
python3 apps/desktop/eval/test_evaluate.py
python3 apps/desktop/eval/evaluate.py matrix --output /tmp/jargon-eval-matrix.json
```

`validate` prints the corpus counts above. Run Python without `-O`: the tool refuses optimized mode because its checks are assertions.

## Running a model

`evaluate.py run` builds and runs `runner/` with `cargo run --offline`. The runner uses the production `jargon-compose` compiler and `jargon-local-endpoint` service against a llama.cpp server you have already started on a loopback address. It never starts or downloads a model and uses no credentials; non-loopback origins are rejected.

Create a profile file (the `profiles/` directory is git-ignored):

```json
{
  "profile_id": "my-local-model-profile",
  "origin": "http://127.0.0.1:8080",
  "model_alias": "the-server-model-alias",
  "model_file": "/absolute/path/to/model.gguf",
  "runtime_file": "/absolute/path/to/llama-server",
  "tokenizer_embedded_in_model": true,
  "consent": { "synthetic_local_evaluation": true, "remote_submission": false },
  "device_metadata": { "hardware": "machine and RAM" }
}
```

A model with a separate tokenizer uses `tokenizer_file` instead. The listed files must exist and are hashed into the run record.

```sh
python3 apps/desktop/eval/evaluate.py run \
  --profile apps/desktop/eval/profiles/local.json \
  --output apps/desktop/eval/runs/development-001 \
  --case restraint_short-01 --level low --perspective auto \
  --arm jargon --max-jobs 1 --execute
```

- `--max-jobs` is required and must be 1 to 100; a selection larger than the bound is refused rather than truncated.
- The output directory must not exist yet.
- Held-out cases need `--split holdout --final-evaluation`.
- Arms: `synthetic_transcript` (copies the authored input), `minimal_generic` (a fixed minimal-edit prompt from `runner/generic-prompt.txt` sent to the same server's chat-completions endpoint), `jargon`, `jargon_no_context` and `jargon_no_mappings`.
- The runner's HTTP client uses no proxy, follows no redirects, has a 30-second timeout and does not retry. Ctrl-C cancels the current request and keeps completed outputs.

Run records include the corpus, compiler and policy hashes, model, runtime and tokenizer hashes, the runner binary and lock hashes, per-job latency and failures.

## Human ratings

```sh
python3 apps/desktop/eval/evaluate.py blind \
  --run apps/desktop/eval/runs/development-001/run.json \
  --output apps/desktop/eval/runs/ratings-001
```

`blind` writes two independently shuffled forms, `rater-A.json` and `rater-B.json`, with profile and arm removed, and `analyst-key-private.json`, which raters must not see. Forms are blank; each rater fills in an identifier, an attestation, scores from 1 to 5 and the binary judgments described in the form.

```sh
python3 apps/desktop/eval/evaluate.py adjudicate \
  --key apps/desktop/eval/runs/ratings-001/analyst-key-private.json \
  --rater-a apps/desktop/eval/runs/ratings-001/rater-A.json \
  --rater-b apps/desktop/eval/runs/ratings-001/rater-B.json \
  --output apps/desktop/eval/runs/ratings-001/adjudication.json
```

Disagreements stay pending until a third rater supplies `--decisions`. The importer never averages scores. It rejects changed display text, missing attestations, duplicate raters and malformed scores.

```sh
python3 apps/desktop/eval/evaluate.py report \
  --run apps/desktop/eval/runs/development-001/run.json \
  --ratings apps/desktop/eval/runs/ratings-001/adjudication.json \
  --output apps/desktop/eval/runs/development-001/report.json
```

Reports break results down by profile, arm, family, category and settings combination, with Wilson 95% intervals and the identity of each failure. Rejected or missing model responses stay in the denominators.

## Bundled-model machine checks

`jargon/run.sh CHECKOUT_APPS_DESKTOP LABEL [WORK_DIR]` builds `jargon/harness` against the `jargon-compose` and `jargon-local-endpoint` crates of the given checkout, starts the installed bundled Qwen3 4B runtime from `~/Library/Application Support/com.jargon.desktop` on a free loopback port with the app's flags, runs `jargon/cases.json` into `jargon/runs/LABEL/`, and stops the server. `python3 -I jargon/check.py --label LABEL [--label OTHER]` then writes `jargon/report.md` and `jargon/machine-check.json`: schema validation, must-keep facts, forbidden additions, new numbers and length ratio per case. These are machine checks, not a quality score.

## Held-out generalization set

`jargon/cases-holdout.json` holds 48 blind cases (3 each for 14 vocabulary categories plus 6 `restraint` cases) in the same format as `jargon/cases.json`. Inputs describe a term of art without naming it, in wording unlike `cases.json`; `expected_terms` list the term an expert would use with reasonable alternatives. It exists to measure whether vocabulary changes generalize, so never tune on it: do not read its cases while editing vocabulary, and do not add its ids or phrasings to `cases.json`. Run it with the same harness and score it with `check.py --cases`:

```sh
CASES=$PWD/apps/desktop/eval/jargon/cases-holdout.json OUT_DIR=$PWD/apps/desktop/eval/jargon/runs/holdout-LABEL \
  apps/desktop/eval/jargon/run.sh $PWD/apps/desktop holdout-LABEL
python3 -I apps/desktop/eval/jargon/check.py --cases apps/desktop/eval/jargon/cases-holdout.json --label holdout-LABEL
```

`--cases` defaults to `cases.json`.
