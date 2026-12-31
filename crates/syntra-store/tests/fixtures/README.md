# History migration fixtures

Each database was written with the corresponding tagged Syntra release using its own `syntra-store` test helpers and `syntra-core` types. The SQLite page size was reduced to 512 bytes with `VACUUM` after closing the store. All records use synthetic values.

The samples cover schema versions 5, 7 and 12. Each has a local workspace, WSL target facts, a quota failure, a completed task, two queued messages in reverse alphabetical order and an unsent draft. The draft and both queued messages reference the same fictional PNG. Version 5 predates turn records. Version 7 records completion without a separate failure flag.

`v0.6.0.sqlite3` uses schema version 13 and block format 6. It adds an answered question, a follow-up linked to an answer, a completed turn with token usage, a resolved cybersecurity warning, a queued answer and statistics records.

Keep these files unchanged when the current serializers evolve. Add another tagged sample if a new format needs coverage.
