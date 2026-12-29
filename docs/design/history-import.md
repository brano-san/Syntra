# Importing CLI conversations

Open **Import conversations** in the project menu. Choose an environment and a provider with local history, filter the results and select conversations. **Select filtered** includes every matching page. Changing the search keeps previous selections. **Clear selection** clears every page. Choose a destination and confirm with **Import selected**. Local imports can use **Chat without a project**. WSL imports require a project for the same Linux user.

The original files stay untouched. Each imported conversation starts as a read-only local copy. To continue, open **Local copy**, select messages to review, then add them to the draft. Sending starts a clean provider thread. No previous messages are sent automatically.

## Recovering an older import

Browse the same environment and provider and select a conversation marked **Imported**. Check **Recover a separate copy** and confirm the import. Syntra preserves the original tab, messages, edits and draft. Each source can have one recovered copy in addition to its original import. Repeating a normal import skips existing copies. If the CLI deleted the original content, Syntra cannot reconstruct it.

## Codex identity and limits

The environment, profile, provider and native thread ID identify a conversation. Rollouts under sessions and archived_sessions with matching IDs are read together. A fork has its own ID. A thread with an explicit subagent parent is stored as a read-only agent stream when the parent is present. If metadata is missing, the validated rollout UUID provides a fallback and a warning. A conflicting ID is rejected.

Previews scan a bounded prefix. For large files the list shows file size, and for grouped rollouts it shows the number of source files. A complete conversation, including its agents, can contain up to 32,768 records, 16 MiB of parsed content and 500 agent streams. The project attachment check covers up to 128 references across the whole conversation. Comparison verifies all files in a grouped import. A change to that group is reported as divergence because a single append-only prefix cannot establish what changed across several files.

The existing JSON import stamp accepts two optional flags for grouped and recovered copies. Both default to false. No database schema change or automatic rewrite of old conversations is needed.
