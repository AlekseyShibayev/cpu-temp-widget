# SPDX-License-Identifier: MIT
CARGO ?= cargo
BINDIR ?= $(HOME)/.local/bin
XDG_DATA_HOME ?= $(HOME)/.local/share
APPDIR ?= $(XDG_DATA_HOME)/applications
ICONDIR ?= $(XDG_DATA_HOME)/icons/hicolor/scalable/apps
BINARY := target/release/health-widget

.PHONY: build test install uninstall

build:
	$(CARGO) build --release --locked

test:
	$(CARGO) test --locked

install: build
	install -d "$(BINDIR)" "$(APPDIR)" "$(ICONDIR)"
	install -m 755 "$(BINARY)" "$(BINDIR)/health-widget"
	install -m 644 icons/health-widget.svg "$(ICONDIR)/health-widget.svg"
	esc=$$(printf '%s' "$(BINDIR)/health-widget" | sed 's/[\\&|]/\\&/g'); \
	sed "s|@EXEC@|\"$$esc\"|g" packaging/health-widget.desktop.in > "$(APPDIR)/health-widget.desktop"; \
	chmod 644 "$(APPDIR)/health-widget.desktop"
	-@command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "$(XDG_DATA_HOME)/icons/hicolor" >/dev/null 2>&1 || true
	-@command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$(APPDIR)" >/dev/null 2>&1 || true

uninstall:
	rm -f "$(BINDIR)/health-widget" \
		"$(APPDIR)/health-widget.desktop" "$(ICONDIR)/health-widget.svg"
	-@command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -f -t "$(XDG_DATA_HOME)/icons/hicolor" >/dev/null 2>&1 || true
	-@command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$(APPDIR)" >/dev/null 2>&1 || true
