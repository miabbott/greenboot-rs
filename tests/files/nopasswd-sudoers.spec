Name: nopasswd-sudoers
Version: 1.0
Release: 1%{?dist}
Summary: Allow admin passwordless sudo
License: MIT
BuildArch: noarch

%description
Read-only sudoers drop-in granting the admin account passwordless sudo.
Used by the greenboot-rs rhel-9.9 ostree test, where no kickstart
post-install fragment ever runs, so the rule ships in the commit.

%install
mkdir -p %{buildroot}/etc/sudoers.d
printf "admin ALL=(ALL) NOPASSWD: ALL\n" > %{buildroot}/etc/sudoers.d/admin
chmod 0440 %{buildroot}/etc/sudoers.d/admin
chown root:root %{buildroot}/etc/sudoers.d/admin

%files
/etc/sudoers.d/admin
