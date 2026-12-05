NAME=	lightcraft
APPDIR=	~/Applications

.PHONY: run build release save app clean-debug clean

run:
	cargo run --features heif --release -p $(NAME)

build release:
	cargo build --features heif --release -p $(NAME)

# LightCraft.app (opens from the Finder), ad-hoc signed. Also writes a DMG
# and a CLI zip to dist/ as a side effect of the packager.
app:
	packaging/macos/package.sh --arch aarch64

install:
	rm -rf $(APPDIR)/LightCraft.app
	ditto target/macos-package/LightCraft.app $(APPDIR)/LightCraft.app

# Test and debug builds (most of target/, ~70 GB); keeps the release app, so
# `make run` stays quick.
clean-debug:
	cargo clean --profile dev

# Everything in target/; the next `make run` rebuilds the app from scratch.
clean:
	cargo clean
