# Script event queue

`queue.txt` is the depth, the other-answer limit, the overflow names, and the representative accept/drop steps. `queue.sha256` is SHA-256 over the full decision list those steps come from, including the `reset` line. `tools/event-queue-oracle` writes both from Tranquillity pin `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. The Rust test replays the same posts and checks the digest and the representative lines.
