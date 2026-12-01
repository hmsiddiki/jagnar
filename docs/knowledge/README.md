# Publishing Jagnar's knowledge

Since O1-K (0.1.60) Jagnar's knowledge is made in its own private workspace, `jagnar-brain`
(E:\Projects\jagnar-brain; its README explains each folder), and released on its own, separate from app updates.

- Every machine (This PC, laptop, Mac, servers) looks for a newer release at the same time as its app update check
  (two minutes after start, then hourly, and when "Check for updates" is pressed). A newer release with a good
  signature is taken by itself, kept in the machine's own database (the signature is checked again on every read)
  and one Inbox line says what it learned. No machine ever takes an older release.
- Published at `https://download.jagnar.com/releases/knowledge2.json` + `.sig` (format 2, `src-tauri/src/knowledge_pack.rs`).
  Each part says the oldest Jagnar it needs; an older Jagnar skips that part and takes the rest.
- A release never changes the user's memory, settings, model order, run rules or never-lists. Smart responses only
  use what a run already does: wait (like an outage), or tell the step's next try in its log.

## Release

```
node scripts/release-knowledge.mjs E:\Projects\jagnar-brain --dry-run
node scripts/release-knowledge.mjs E:\Projects\jagnar-brain
```

It puts the release together and checks every part (`jagnar-knowledge build`), refuses a version that is not newer
than the published one, runs the baseline with the new smart responses (`JAGNAR_TEST_KNOWLEDGE`), signs on This PC
with `%APPDATA%\Jagnar-publisher\knowledge.key` and checks the signature against the key built into Jagnar, keeps the
signed copy in the workspace (`released/`), uploads both files (checked by SHA-256 from outside) and adds the short
post on jagnar.com (category Knowledge, `scripts/site/add-knowledge-post.php`). Every release asks the owner before it
goes online.

## Format 1 (before 0.1.60)

`knowledge.json` here is the format 1 file older windows read at `https://download.jagnar.com/releases/knowledge.json`
(guides and free providers, used after the user's Yes). It stays as it is; new knowledge goes into format 2 only.

## The key

- The private key file stays with the publisher: never in a repository and never in the published folder. Keep a
  backup; without it no new knowledge can be published for the Jagnar versions already out.
- `jagnar-knowledge keygen <file>` makes a new pair (it never replaces an existing file). A new pair means a new
  public key in `knowledge.rs` and a new Jagnar release; older Jagnar versions keep trusting only the old key.
