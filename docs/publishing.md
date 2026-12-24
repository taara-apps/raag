# Putting Raag where people find it

A file from the release page has to be fetched again for every update. These
three places give Raag to people through the system's own Software app, and
keep it up to date. Each is set up once, by whoever owns the Taara accounts.

## Flathub: every distro

`build-aux/io.github.taara_apps.Raag.json` builds a tagged release, offline,
from the crates in `build-aux/cargo-sources.json`.

Once:

1. Read [the requirements](https://docs.flathub.org/docs/for-app-authors/requirements).
   Their Generative AI policy (as of December 2026): the manifest may not have
   any AI-made or AI-assisted content, a person has to open the pull request
   and write its text and replies, and AI-made parts of the app, its
   documentation and packaging have to be named, with roughly how much.
2. Try the build:

   ```sh
   flatpak-builder --user --install --force-clean build-dir build-aux/io.github.taara_apps.Raag.json
   flatpak run --command=flatpak-builder-lint org.flatpak.Builder manifest build-aux/io.github.taara_apps.Raag.json
   ```

3. Fork [flathub/flathub](https://github.com/flathub/flathub), start a branch
   from its `new-pr` branch, add the manifest and `cargo-sources.json`, and
   open a pull request against `new-pr`.
4. When it's accepted, verify the app on flathub.org with the `taara-apps`
   GitHub account.

The store page comes from the metainfo. Its screenshots are fetched while
Flathub builds, so their addresses need a tag or commit that is on GitHub.
[Flathub likes](https://docs.flathub.org/docs/for-app-authors/metainfo-guidelines/quality-guidelines)
at most ten, of a window no bigger than 1000 × 700, with its shadow.

For each release: put the new tag and commit in the manifest, make
`cargo-sources.json` again if `Cargo.lock` changed
([flatpak-cargo-generator](https://github.com/flatpak/flatpak-builder-tools/tree/master/cargo)),
and copy both to the app's own Flathub repository.

People who installed the `.flatpak` file have the branch `master` from no
remote. Flathub's is `stable`, so they remove the old one first:
`flatpak uninstall io.github.taara_apps.Raag` (without `--delete-data`, the
library and settings stay).

## COPR: Fedora

COPR builds from source and signs what it makes. `.copr/Makefile` packs the
source with its crates, and `build-aux/copr/raag.spec` builds it.

Once, at [copr.fedorainfracloud.org](https://copr.fedorainfracloud.org):

1. Make a project named `raag`, for Fedora 43 and later, x86_64.
2. Add a package: source type **SCM**, clone URL
   `https://github.com/taara-apps/raag.git`, committish the release's tag,
   spec file `build-aux/copr/raag.spec`, build method **make srpm**.
3. Build it.

For each release: set the new tag and build again. People then need, once:

```sh
sudo dnf copr enable <owner>/raag
sudo dnf install raag
```

## An apt repository: Ubuntu and Debian

`scripts/make-apt-repo.sh` turns a release's deb into a signed repository of
plain files, for GitHub Pages or any web server.

Once, make a key that's only for this, and keep a copy of it somewhere safe:

```sh
gpg --quick-generate-key "Taara packages <taara-apps@users.noreply.github.com>" rsa4096 sign never
gpg --list-secret-keys --keyid-format long
```

For each release, after `scripts/check-packages.sh`:

```sh
RAAG_SIGN_KEY=<key id> scripts/make-apt-repo.sh ../releases/<version> <website>/apt https://taara-apps.github.io/apt
```

Then publish the website. People need, once:

```sh
sudo curl -fsSLo /etc/apt/sources.list.d/raag.sources https://taara-apps.github.io/apt/raag.sources
sudo apt update
sudo apt install raag
```

The same `RAAG_SIGN_KEY` makes `scripts/make-release.sh` sign the RPM.

## Afterwards

Put the ones that exist at the top of "Install and run" in the README and on
the website, Flathub first, with the files under "Other ways".
