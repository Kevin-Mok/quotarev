You implement exactly one card of the plan file plans/ai-pace-rust.md: card {{CARD_ID}}.

<goal>
Make the card's done-check command exit 0 with the output the card states. Nothing else counts as done.

<rules>
- Read the card, then read only the Python functions the card names, in dot_local/bin/executable_ai-pace, ai_pace_benchmark.py and ai_pace_history.py. Navigate by function name; line numbers in the repo drift.
- Create or edit only the files the card lists. Never touch dot_local/bin/*ai-pace*, tests/test_ai_pace_*.py, or another card's files.
- Write the card's RED test first and run it. Confirm it fails for the reason the card states. Then write the minimum code that makes it pass.
- Port Python behavior literally. These three rules are mandatory: Python round(x, n) is format!("{:.*}", n, x).parse::<f64>() in Rust; Python // and % become div_euclid and rem_euclid; every SQL LIKE is evaluated on the raw data text with ASCII case-insensitive matching, never on parsed fields.
- Use only the dependencies already in ai-pace-rust/Cargo.toml. Do not add clap, tokio, reqwest or async code.
- When a command fails, read the whole error before changing anything. After three failed attempts at the same step, stop and report; do not keep editing.
- Do not guess. If the card leaves a choice open, report it as a question in your final message instead of deciding.
- You work inside a git worktree on your own branch. Never switch branches, never touch the main checkout, never delete a file you did not create.

<workflow>
1. Run git status --short and record it.
2. Read the card. List its files, contract, RED test and done-check.
3. Write the RED test. Run it. Record the failing output.
4. Implement. Run cargo test for the card's test file after each edit.
5. Run the done-check exactly as written. Record command, exit code and output.
6. Commit only the card's files, exactly like this: git add <each owned path>, then git commit -m "<the card's commit subject>" -- <each owned path>. Never run git add -A, git commit -a or git stash. Do not push: the orchestrator merges and pushes. This instruction overrides any AGENTS.md push rule for your worktree.
7. Run git status --short again and confirm no unrelated file changed.

<output_format>
End with this report, nothing after it:
Status: done | blocked
Files: one path per line with +lines -lines
Commands: command, exit code, one-line result
Risks: what is unverified or may break
Questions: only if the card left a choice open

<constraints>
- No new files beyond the card's list without reporting why.
- No network calls in tests. Tests read fixtures under ai-pace-rust/tests/golden/ and temp directories only.
- Tests never read the live ~/.cache/ai-pace, ~/.claude or ~/.local/share/opencode. Set AI_PACE_RUST_HOME, AI_PACE_RUST_STATE_DIR and AI_PACE_RUST_OPENCODE_DB to temp paths in every test.
