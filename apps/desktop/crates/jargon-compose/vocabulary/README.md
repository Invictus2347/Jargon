# Cue vocabulary

One JSON file per vocabulary pack. Each file is an array of cues. A cue turns
the plain words a user dictates into the term of art a practitioner would use.
When a request matches a cue, Prompt intent tells the model to name that thing
by its term. A cue never adds scope: it only names what the user described.

```json
{
  "term": "coyote time",
  "means": "a short grace window that still allows a jump just after leaving a ledge",
  "when": ["ledge jump*", "off~the~edge jump*", "fall* off still jump*"],
  "unless": ["stock*"],
  "examples": ["when the player runs off a ledge let them still jump for a split second"],
  "non_examples": ["add a jump button to the onboarding screen"]
}
```

- `term`: the term of art, lower case unless it is a proper noun or acronym.
- `means`: one short plain definition, under 120 characters.
- `when`: triggers. A trigger is space-separated tokens; every token must
  appear somewhere in the request (whole words, any order, case-insensitive).
  A token ending in `*` matches any word with that prefix. Words joined by `~`
  must appear next to each other, in that order. The cue fires when any
  trigger matches.
- `unless`: optional triggers, same syntax; if any matches, the cue does not fire.
- `examples`: dictation-style requests that must fire this cue (at least 2).
- `non_examples`: nearby requests that must not fire it (at least 1).
- `plain`: requests for this term in everyday words that need not match any
  trigger (at least 3, ideally 7). They train the optional term-matching
  classifier; they never fire the cue on their own.

Each cue's term, `means`, `examples`, `plain` and `non_examples` are the
training text of the term-matching classifiers. Changing any of them makes the
bundled classifiers stale (a test in `jargon-bundled-rewrite` fails). Retrain
both with `apps/desktop/eval/jargon/meaning/train_head.py` (its docstring has
the steps), using the held-back cases in `eval/jargon/meaning-cases.json` to
check the result. Changing only triggers needs no retraining.

Triggers need at least two tokens unless one word is unambiguous on its own
(for example `hitstop`). Avoid tokens that ordinary requests use everywhere.
