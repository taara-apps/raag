# COPR ("SCM" source, "make srpm") runs this to make the source RPM, as root
# in a Fedora with network. The build itself is offline, so the crates are
# packed in beside the source. See docs/publishing.md.
version := $(shell sed -n 's/^version = "\(.*\)"$$/\1/p' Cargo.toml | head -1)
outdir ?= .
work := $(shell mktemp -d)

srpm:
	command -v cargo >/dev/null && command -v rpmbuild >/dev/null || dnf install -y cargo rpm-build git tar xz
	git -c safe.directory='*' archive --format=tar.gz --prefix=raag-$(version)/ -o $(work)/raag-$(version).tar.gz HEAD
	cargo vendor --locked --versioned-dirs $(work)/vendor > $(work)/vendor.toml
	tar -C $(work) -cJf $(work)/raag-$(version)-vendor.tar.xz vendor
	sed 's/@VERSION@/$(version)/' build-aux/copr/raag.spec > $(work)/raag.spec
	rpmbuild -bs --define "_sourcedir $(work)" --define "_srcrpmdir $(outdir)" $(work)/raag.spec
	rm -rf $(work)

.PHONY: srpm
