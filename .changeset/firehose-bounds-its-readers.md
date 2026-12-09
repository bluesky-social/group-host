---
default: patch
---

# The firehose bounds what a reader can hold

`com.atproto.sync.subscribeRepos` reads at most 64 KiB of any message a reader sends, closes a reader who breaks the protocol with the close codes the reference uses (1002, 1007 or 1009), and gives a reader who never reads 10 seconds to take its close before letting the connection go. A blob kept with a bare type such as `png` is served as `image/png`, as the reference PDS serves it.
