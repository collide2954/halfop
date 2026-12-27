# There are no debug packages, so the build needs no debug information either. The programs keep the names of their
# functions, with which a report of a crash is readable.
%global debug_package %{nil}
%global rustflags_debuginfo 0

Name:           halfop
Version:        2026.12.0
# A build between two releases has `snapshot`, which sorts before the release.
Release:        %{?snapshot:0.%{snapshot}}%{!?snapshot:1}%{?dist}
Summary:        IRC app that stays connected while its window is closed

SourceLicense:  GPL-3.0-or-later
# The licenses of the crates in both programs. `packaging/build.sh` compares this line with the build.
License:        GPL-3.0-or-later AND Apache-2.0 AND BSD-3-Clause AND ISC AND MIT AND Unicode-3.0 AND Zlib AND (Apache-2.0 OR ISC) AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0) AND (Apache-2.0 OR MIT) AND (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT) AND (LGPL-2.1-or-later OR Apache-2.0 OR MIT) AND (MIT OR Unlicense)
URL:            https://github.com/collide2954/halfop
Source0:        halfop-%{version}.tar.gz
# The crates of Cargo.lock, so that the build needs no network.
Source1:        halfop-%{version}-vendor.tar.zst

ExclusiveArch:  x86_64

BuildRequires:  cargo-rpm-macros >= 26
BuildRequires:  appstream
BuildRequires:  desktop-file-utils
BuildRequires:  gcc
BuildRequires:  systemd-rpm-macros
BuildRequires:  pkgconfig(gtk4) >= 4.20
BuildRequires:  pkgconfig(libadwaita-1) >= 1.9
BuildRequires:  pkgconfig(sqlite3)

Requires:       hicolor-icon-theme
# The keyring for passwords. GNOME 51 has `oo7-daemon`, and must not get a second one next to it.
Recommends:     (oo7-daemon or gnome-keyring)

%description
Halfop is an IRC app for GNOME with a background part. The background part
starts with the login, keeps the connections open, and stores each message.
The window can close and open at any time.

%prep
%autosetup -a1
%cargo_prep -v vendor

%build
%cargo_build
%{cargo_license_summary}
%{cargo_license} > LICENSE.dependencies
%{cargo_vendor_manifest}

%install
install -Dpm 0755 target/rpm/halfop %{buildroot}%{_bindir}/halfop
install -Dpm 0755 target/rpm/halfop-service %{buildroot}%{_libexecdir}/halfop-service
install -Dpm 0644 data/halfop.service data/halfop-crashed.service -t %{buildroot}%{_userunitdir}
install -Dpm 0644 data/io.github.collide2954.Halfop.desktop -t %{buildroot}%{_datadir}/applications
install -Dpm 0644 data/io.github.collide2954.Halfop.metainfo.xml -t %{buildroot}%{_metainfodir}
install -Dpm 0644 data/io.github.collide2954.Halfop.svg -t %{buildroot}%{_datadir}/icons/hicolor/scalable/apps
install -Dpm 0644 data/io.github.collide2954.Halfop-symbolic.svg -t %{buildroot}%{_datadir}/icons/hicolor/symbolic/apps

%check
# The tests of the code run in CI before this build.
desktop-file-validate %{buildroot}%{_datadir}/applications/io.github.collide2954.Halfop.desktop
nm --demangle %{buildroot}%{_bindir}/halfop | grep -q ' halfop::main$'
nm --demangle %{buildroot}%{_libexecdir}/halfop-service | grep -q ' halfop_service::main$'
# Only the tests of the code can cause a panic.
(! grep --quiet HALFOP_PANIC %{buildroot}%{_bindir}/halfop %{buildroot}%{_libexecdir}/halfop-service)
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/io.github.collide2954.Halfop.metainfo.xml

# There are no scriptlets. The window enables the unit for its user, and an update leaves the connections open until the
# user restarts the background part.

%files
%license LICENSE
%license LICENSE.dependencies
%license cargo-vendor.txt
%{_bindir}/halfop
%{_libexecdir}/halfop-service
%{_userunitdir}/halfop.service
%{_userunitdir}/halfop-crashed.service
%{_datadir}/applications/io.github.collide2954.Halfop.desktop
%{_metainfodir}/io.github.collide2954.Halfop.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/io.github.collide2954.Halfop.svg
%{_datadir}/icons/hicolor/symbolic/apps/io.github.collide2954.Halfop-symbolic.svg

%changelog
* Sun Dec 27 2026 collide2954 <collide2954@users.noreply.github.com> - 2026.12.0-1
- Start the package
