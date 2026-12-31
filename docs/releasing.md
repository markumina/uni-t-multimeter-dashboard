# Packaging and releases

The initial binary distribution is an `amd64` `.deb` for Ubuntu 22.04 and newer. Build on Ubuntu 22.04 so linked glibc requirements do not silently exclude that baseline. A build on a newer distribution may require newer runtime libraries.

## Local package build

Install the source-build prerequisites listed in the README, plus `dpkg-dev`, `binutils`, `jq`, and `desktop-file-utils`, then run:

```sh
./scripts/package-deb
```

Outputs:

```text
target/dist/uni-t-multimeter-dashboard_0.1.0-1_amd64.deb
target/dist/SHA256SUMS
```

The upstream version comes from `Cargo.toml`; `-1` is the packaging revision. `--no-build` reuses the existing release executable and is intended only for inspecting packaging changes. Always rebuild from the selected source before a release.

The script stages files under `target/`, calculates linked-library requirements with `dpkg-shlibdeps`, adds the graphics libraries loaded dynamically at runtime, and builds a root-owned archive without requiring root. It includes upstream dependency license notices.

The package installs:

| Path | Contents |
| --- | --- |
| `/usr/bin/uni-t-multimeter-dashboard` | Native executable |
| `/usr/share/applications/` | Application-menu entry |
| `/usr/share/icons/hicolor/scalable/apps/` | Application icon |
| `/usr/lib/udev/rules.d/70-uni-t-multimeter.rules` | Access rule for the supported USB cable |
| `/usr/share/doc/uni-t-multimeter-dashboard/` | Documentation, changelog, and license notices |

The package reloads udev rules on configuration and removal when udev is available. It does not change device permissions globally, trigger all USB devices, start the application as root, or remove user data. Reconnect the cable after installation.

## Validation

The build script automatically checks the archive. To inspect an existing package:

```sh
./scripts/check-deb target/dist/uni-t-multimeter-dashboard_0.1.0-1_amd64.deb
```

This extracts into `target/`, checks metadata, checksums, root ownership, the desktop entry, maintainer-script syntax, and the executable's help output. Extraction is not an installation test.

The CI workflow additionally installs and removes the package on an Ubuntu runner. Before publication, test in clean Ubuntu desktop installations with the physical meter: launch from the application menu, connect after replugging the cable, record and replay a session, upgrade, and remove the package. Confirm that settings and recordings survive. A display-free CI runner cannot validate these desktop and USB interactions.

## Prepare a release after merging

1. Merge the reviewed PR into `main`.
2. Set the intended version in `Cargo.toml` and update its release notes under `docs/releases/` through a reviewed change.
3. Confirm the checks pass, then create and push an annotated tag such as `v0.1.0` at the approved commit.
4. Run **Actions → Prepare release** from `main`, supplying the existing tag.
5. Leave **Create a draft GitHub Release** disabled to build downloadable workflow artifacts only. Enable it when ready to create a draft with the `.deb`, `SHA256SUMS`, and prepared notes.
6. Test the assets, review the draft, then publish manually.

The workflow verifies that the tag matches the Cargo version and points to a commit on `main`. It does not create tags or publish a release automatically. Re-running draft creation for an existing release fails rather than replacing its assets.

GitHub requires a `workflow_dispatch` workflow to exist on the default branch before it can be run manually. See [GitHub's manual workflow documentation](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow) and the [GitHub CLI release command](https://cli.github.com/manual/gh_release_create).

## APT repository

A downloadable `.deb` supports installation, upgrade, and removal through APT/dpkg. It does not provide automatic updates by itself. A hosted, signed APT repository can be added later if ongoing distribution warrants it; no repository endpoint or signing infrastructure is configured by this project yet.

## Data locations

Installed Linux copies follow the [XDG Base Directory specification](https://specifications.freedesktop.org/basedir-spec/latest/): settings in the configuration directory and recordings in the data directory. `--data-dir` explicitly selects a portable workspace. `run.sh` uses this option to preserve the source checkout's existing data layout.
