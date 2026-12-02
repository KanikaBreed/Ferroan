# Ferrobot local chat

`chat-pin9.cap` is four datagrams from one Pin9 `cargo xtask live run ferrobot grid` capture. Pin9 is `41f18f983bb2bfc82e033fed410d361ba57d5aa4`. The bodies are the captured datagrams. `check_udp` on that unredacted selection reproduced those bytes, and the file stored here is the redacted copy: session, agent, name, circuit and address fields are the placeholders. The say text is kept so the two directions stay distinct.

Neither `ChatFromViewer` nor `ChatFromSimulator` has a range field. The range is the `ChatModule` distance for the type: whisper 10 m, say 20 m, shout 100 m. This exchange is a channel 0 say, so the distance is 20 m. The template marks `ChatFromViewer` Zerocoded. The sender keeps that flag only when the coded form is not larger. These captured says are not zero-coded. Another valid say can be, and the checker accepts either client encoding. The server packet stays reliable and not zero-coded. `ChatFromSimulator` is Unencoded. C# sends it reliable and not zero-coded. Each datagram has an empty extra header. The order is the companion's `ChatFromViewer`, the region's `ChatFromSimulator` of that text, Ferrobot's `ChatFromViewer`, and the region's `ChatFromSimulator` of that text.

`cargo xtask live run ferrobot`, `cargo xtask live run ferrobot grid` and `cargo xtask live run ferrobot grid --region ferroan` compare the same exchange with this file. Region instant messages stay out of the Ferroan run.

To record it again, run `cargo xtask live run ferrobot grid` under the shared live lock with a free port base and `UseSharedCompilation=false`. Then, with `FERROBOT_CHAT_CAPTURE` set to that run's `capture-udp.cap` and `FERROBOT_CHAT_OUT` set to `fixtures/ferrobot/chat-pin9.cap`:

```
cargo test -p xtask write_the_pin9_fixture_when_asked -- --exact
```

Read the redacted file before committing it.
