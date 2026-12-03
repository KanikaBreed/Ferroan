# Script event queue

`queue.txt` is the depth, the other-answer limit, the overflow names, and the pin conditions the oracle found in `RuntimeState.QueueEvent` and `PhloxExecutionScheduler`. `queue.sha256` is SHA-256 of that file. The oracle does not simulate the posts. The Rust test checks the digest, then applies those conditions: 64 ordinary events, a dropped ordinary event, the four overflow kinds, and another script's answer dropped at 32. A take from the front and the 256-event retention cap are Ferroan bounds and are not in this file.
