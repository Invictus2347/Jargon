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

Triggers need at least two tokens unless one word is unambiguous on its own
(for example `hitstop`). Avoid tokens that ordinary requests use everywhere.
