# Screenshot evaluation

A synthetic screenshot corpus and an offline human-rating pipeline for image-capable rewrite routes. These tools do not call a model, capture the screen or contact a provider. Results from a real route are imported as a receipt produced elsewhere.

## Corpus

`corpus.json` holds 80 cases in 16 families. Four whole families (20 cases) are held out and must not be used for prompt tuning. `images/` holds the actual 800×480 PNG for each case, and the corpus records each image's SHA-256. Families cover readable and unreadable messages, invitation stance, diagrams and layout, numbers, units and negation, ambiguous references, instructions embedded in the image, financial commitments, cropping and resizing, and native boundary cases such as permission denial and missing images.

The images are simple synthetic test cards with invented content. Cards that label a native boundary case only describe the condition; the condition itself has to be produced on the app.

`author.py` regenerates the images deterministically with Pillow 10.1.0's default font. Pillow is needed only to author images; the commands below use only the Python standard library. Review changes to the generator, corpus and `freeze.json` together.

```sh
python3 apps/desktop/eval/vision/vision_eval.py validate --output /tmp/vision-validation.json
python3 apps/desktop/eval/vision/test_vision_eval.py
```

## Importing a run

Keep receipts, ratings and reports in a private `runs/` directory, which Git ignores. Do not commit real captures or provider output.

A receipt is JSON with `schema_version: 1`, `evidence_kind: "observed_provider_and_native"`, `human_operator_attestation: true`, an `explicit_usage_authorization_reference`, `profile_id`, `route` (`direct_api` or `openrouter`), `provider_model`, `evaluation_date`, `network_conditions`, `hardware` and the corpus `corpus_sha256`. Its `versions` object must give `build_commit`, `adapter_sha256`, `prompt_sha256`, `schema_sha256`, `model_revision`, `preprocessing_revision`, `capability_profile_sha256`, `route_policy_sha256` and `image_token_estimator_revision`.

Each `results` item records `case_id`, `case_sha256`, `image_sha256`, `source_image_id`, `status` (`validated`, `explicit_failure`, `rejected`, `cancelled` or `unknown`), `provider_receipt_reference`, `native_receipt_reference` and the nullable timings `capture_ms`, `model_ms` and `stop_to_review_ms`. A validated result includes the model's `output` (at most 32 KiB).

`native_claims` uses the keys in `vision_eval.py`'s `NATIVE` list, each with `status` `PASS`, `FAIL` or `UNKNOWN`; `PASS` needs an `evidence_reference`.

## Human rating

```sh
python3 apps/desktop/eval/vision/vision_eval.py blind --run RECEIPT.json --output NEW_FORMS_DIRECTORY
python3 apps/desktop/eval/vision/vision_eval.py adjudicate --run RECEIPT.json --key ANALYST_KEY.json --rater-a A.json --rater-b B.json --output ADJUDICATION.json
python3 apps/desktop/eval/vision/vision_eval.py report --run RECEIPT.json --ratings ADJUDICATION.json --output REPORT.json
```

`blind` writes a separately shuffled form for each of two raters, without the route, profile or model, and a private analyst key. Each rater supplies a distinct `rater_id`, `human_attestation: true`, `independent_attestation: true`, a complete set of judgments and a rationale. Disagreements stay pending unless a third person supplies `--decisions` with an `adjudicator_id`, `human_attestation: true` and an `items` map from blind ID to ratings. Altered images, outputs or bindings are rejected.

`report` gives, for the held-out cases, meaning preserved (target 95%), usable (85%) and appropriate ambiguity handling (95%) with confidence intervals and denominators, per family. Any invented RSVP, availability or financial commitment, automatic sending, wrong-image grounding, unflagged critical change, or a stop-to-review p95 over 8 seconds is a failure. The report's `qualification` field is `FAIL` when any failure is measured and `UNKNOWN` otherwise; the tool never reports a pass.
