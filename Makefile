.PHONY: run clean-debug clean

run:
	cargo run --features heif --release -p lightcraft

# Test and debug builds (most of target/, ~70 GB); keeps the release app, so `make run` stays quick.
clean-debug:
	cargo clean --profile dev

# Everything in target/; the next `make run` rebuilds the app from scratch.
clean:
	cargo clean
