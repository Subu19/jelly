# Shortcuts for dev/release: make release V=v0.2.0
.PHONY: build release

build:
	dev/release build $(V)

release:
	dev/release publish $(V)
