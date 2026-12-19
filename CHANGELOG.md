# Changelog

## Unreleased
- **`ht totp enable USER`**: a second step for SSH logins of one person, the key and then a six-digit code from an authenticator app (`libpam-google-authenticator`, installed by you). It refuses unless the person already logs in with a key and passwords are off; it keeps everyone else on the key alone; it is undone by a systemd timer in five minutes unless `ht fix confirm ID` is run from a NEW session; `ht totp disable` puts every file back exactly. Checked in CI in a VM with a real login by key and code on Ubuntu 24.04, 26.04 and Debian 13, including the timer.
- **`ht netplan`**: the network settings of netplan, read only (interfaces, DHCP, addresses, DNS).
- CI scenarios on a real system for people (add with a key, switch off and on, delete), one package upgrade and netplan.
- **Drift** also watches key files by checksum (`sshd_config` and its drop-ins, `sudoers`, cron, PAM for ssh and sudo, `ld.so.preload`, hosts, public host keys) and set-uid/set-gid programs; a changed file is told by its path. Checked in CI on a real system (`cargo xtask vm <distro> drift`).
- **Fix:** the logrotate rule used `su #0 #4`, which logrotate refuses; it now writes user and group names. Found by the new CI scenario on a real logrotate.
- CI scenario `maintain` also covers CIS fix and undo, cleanup, logrotate and the update list, on Ubuntu 24.04, 26.04 and Debian 13.
- Releases carry a signed statement of where each file was built (GitHub build provenance): `gh attestation verify FILE --repo OleksiiShcherbyna/HostTuner`. Takes effect with the next tagged release; not yet run.
- **CI scenario `maintain`** (`cargo xtask vm <distro> maintain`): services, files, a backup and a swap file are changed on a real systemd and checked from outside `ht`, on Ubuntu 24.04, 26.04 and Debian 13.
- Audit: files that may hold passwords or keys (`.env`, private keys, Compose files with a password word) and that every user can read, by name only; Ubuntu Pro and Livepatch status as a note.
- **Ubuntu 26.04 LTS** is on the list of systems where changes are made (`cargo xtask vm ubuntu-26.04` builds the test machine); its QEMU scenarios pass in CI like those of 24.04 and Debian 13.
- **CIS selection: 89 checks** (was 21), all read-only: more kernel settings, SSH ciphers, key exchange (and whether post-quantum exchange is offered), password ageing, mount options of `/dev/shm` and `/tmp`, kernel modules that should be off, old services and packages, system accounts with a shell, duplicate user ids, sudo `use_pty`.
- Audit: open ports are one line (`33 port(s) are open: 22 (sshd), 80 ...`), not one line per port.
- Connection errors in words: DNS, refused, timeout, no route, cut by the server; the window shows what it means before the raw ssh text. At most two new logins at a time go to one server, so a burst cannot trip `MaxStartups` or fail2ban.
- A connection the server cut during the key exchange (`kex_exchange_identification ... Connection reset`, `mux_client_request_session ... Broken pipe`) is tried again up to three times, on a fresh connection, instead of showing the raw ssh error. Only when nothing had run yet.
- The chosen server and the open tab are plain at a glance: tinted ground and an outline in the accent colour. The word to type in a confirmation is smaller, with room around it.
- Tighter spacing: page padding, gaps between cards and the server list are smaller.
- A fix that is already in effect (ufw on) shows a green "already on" instead of the yellow "cannot be applied now", without the long explanation.
- The confirmation window: the word to type (FIREWALL, BASELINE ...) is now a button, one click puts it into the box.
- "Cannot be applied now" reasons on the Security tab are shown in the language of the window, and the ufw one now says plainly that the firewall is already on and what to do next.
- Dependencies: the terminal UI library is updated (ratatui 0.29 to 0.30), which removes two memory-safety advisories in `lru` and an unmaintained `paste`; `cargo audit` on the main workspace is now clean.

- Code audit: every `unsafe` call to the C library is either in the new `sys` module (root check, free disk space) or carries a `SAFETY` comment saying why it is sound; no leaks found (the one deliberate leak is bounded and commented).
- **Drift** (Security tab): take a baseline of the server (users, SSH keys, listening ports, services at boot; word `BASELINE`) and later see in words what appeared or went away. `ht drift status | save`. Checked on Ubuntu 24.04 in a VM (`cargo xtask vm ubuntu-24.04 drift`).
- **More ways to be told**: a chat webhook (Slack, Discord, Mattermost) and ntfy beside Telegram and e-mail; **quiet hours** (nothing is sent between two hours, findings are held and told afterwards). Addresses must be https and cannot break out of the curl config.
- **Alert: backup too old**: when backups are set up, a message if the newest archive is older than N days (3 by default; 0 switches it off), or if there is none yet.
- **Events**: the alerts timer writes what it noticed (a problem, back to normal, an SSH login, a change) to `/var/lib/hosttuner/events.log`, kept eight days; the history card lists them under the graphs.
- **Jump server**: a server can be reached through another one (`user@host:port` in the form, ssh `-J`). The jump server is reached by key or agent only: a password is still never given to anything but the server itself. A changed route forgets the typed passwords.
- Monitoring: the history card also says whether alerts are on and leads to their tab, so both halves of watching a server are seen in one place.
- Import: the servers of PuTTY's saved sessions (`~/.putty/sessions`) are taken together with `~/.ssh/config`.
- `cargo xtask vm <distro> watch`: the history and alerts timers on a real systemd as root in a disposable VM (units start, services run under the sandbox, secret file mode 600, light sandbox with e-mail, everything removed on switching off). It passed on Ubuntu 24.04.
- The score of the Overview is shown beside each server in the list (one number, one formula).
- Wrong sign-in tries are counted on disk: closing the program no longer gives the tries back.

## 0.3.14
- The Mac window is built and attached by the release workflow itself, with its checksum in SHA256SUMS. Before, the checksum was missing, so the in-app update on a Mac could not install and opened the release page instead.
- CI: the window check installs the system libraries it needs (it failed on a missing fontconfig).
- **Smoother interface**: the servers of a folder slide into place when it opens, and the names in the tab rail fade in as the rail widens.
- **Sandbox for the timers**: the services of the history and alerts timers run with no new privileges, a read-only file system except `/var/lib/hosttuner`, read-only homes and no access to kernel settings, modules or control groups; the daily check and alerts that send e-mail (the mail program and apt need more) get the lighter set. Mail is passed to `sendmail -i` so that a line with a single dot in a message cannot cut it short. The properties were accepted and the program ran under them in a systemd user manager; not yet on a system manager as root on a real server.
- **Settings window**: opens in the middle of the program's window (not of the screen), the search field is gone, and the pages are Language and startup, Appearance, Monitoring (reading interval 2-10 s, the dots on the network picture on or off), Connection (how long to wait for a server and how often to check the link, applied to every ssh), Notifications (how often, and system notifications on or off), Server program, Updates, About (with the support button). New: open the last server on start, names in the tab rail.

## 0.3.13
- **Network diagram you can move**: scroll to zoom (about the pointer), drag the background to shift, drag any block to put it elsewhere, buttons for zoom, "fit everything" and "put the blocks back". It sits in a window of fixed height instead of taking half the screen, long lists of containers are broken into stacks of eight, and a click on a block opens a window over the picture with its speed, totals, what it is joined to and its graph (close with the cross or a click on the empty ground).
- **Related containers light up, and the window says more**: choose a block and what belongs with it stays lit (what it is joined to, the others on the same networks, the rest of its Compose project) while everything else fades; a container on several networks is joined to each. The window shows the image, the start time, the Compose project, the published ports and every address with its network; an address copies on a click, and the names it is joined to are buttons that open that block. The server now reports these (`links` carries `image`, `started`, `networks`, `ports`, `project`), so it needs the new `ht`. The container load card on Monitoring names the image next to the name Docker made up (`vibrant_mahavira` is only a random name; the image says what it is).
- **Graphs and rings, figures in place**: the figure in the middle of a ring gauge stood under the ring instead of inside it (an absolutely placed label without a corner), which threw "53%", "34%", "6.53" over the graph cards. Time graphs are drawn by the program itself now: a column of figures at the left that sits on the grid lines (100 % / 50 % / 0, or round speeds), no curve dipping below zero, the same look everywhere.
- **Server list in one style**: every icon button is the same 28 px circle with a hint (select, import, new folder, add), folders have a chevron and a folder icon, the labels of a server are one row of equal small pills with an icon and a figure (problems, security updates, updates, reboot) instead of wrapping words.
- `cargo xtask screens` now also takes `monitor:map` (the diagram with a window open), the pictures show three servers in a folder, and `packaging/screens/tui.sh` takes pictures and the film of the terminal program in an xterm.
- **Alert for a failing disk**: the watcher now tells you when a disk says it is failing or counts sectors it cannot read (a box on the Alerts tab, on by default); it says it once and tells you when it is back to normal.
- **VPN (WireGuard)** (Access tab): set up your own VPN on the server with one button, add devices (each gets its own keys and a ready file, with a QR code for a phone), see who connected and when, remove a device, switch it all off. `ht wireguard status | setup | add | remove | off`. Checked with a real WireGuard interface and a real handshake between two containers. Only `wg0.conf` files with our mark are ever changed.
- **Disk health** (Disk tab): SMART of every physical disk, the verdict, temperature, age, SSD wear, and the counters that rise before a failure (moved, pending and unreadable sectors, media errors), with plain-word warnings; `ht smart` on the server. Needs `smartmontools`.
- **SSH tunnels** (Access tab): a port of this computer to a port beyond the server, a port of the server to this computer, or a SOCKS proxy. Kept per server, started and stopped with a button, stopped when the window closes. Each is an `ssh -N` with the login of its server; the listening side is always localhost.
- **Side rail**: every tab is a rounded tile that lightens under the pointer, the open one is tinted with the accent (no more dark square). The chevron at the top opens the rail with the names and group titles, and closes it again; the choice is kept and the width glides.
- **Server list**: each server is a block with its address and status labels under the name (the address is no longer cut by the label).
- **Top bar**: the real application icon instead of "ht", a taller bar, and a visible search field (⌘K) in the middle.
- **Buttons**: the filled accent buttons are contour buttons now, so the screen is not full of bright colour.
- **Hardware and containers** (Monitoring): temperatures and fans from the kernel, NVIDIA video cards, and the processor and memory of every container; `ht hardware` on the server.
- **Build, packaging and signing are now Rust**, not shell: `cargo xtask release | sign | verify | linux | mac | install-mac | screens`. The old scripts under `tests/` and `packaging/` (and the unused Python helpers) are gone; CI uses the same commands. Mac install is now `cargo xtask install-mac`.
- `docs/competitors.md`: what similar tools have that HostTuner lacks, and the order to do it in.
- **Side menu fits**: the icon rows shrink with the window so all tabs show without scrolling; when the window is too low even so, a fade and an arrow at the foot say there is more.
- **No coloured vertical lines**: the open server in the list, the open terminal tab, the update banner and framed notices are plain tints now.
- The page for several ticked servers is redone like the others (title with icon, flat groups, neutral tiles); long button labels shortened.
- **Network diagram** on Monitoring: the internet, the interfaces, the server, the Docker networks and the containers as blocks joined by lines; dots run along the lines (the denser and faster, the more traffic; the line is thicker the same way), incoming and outgoing apart. A click on a block shows its speed, its totals since the start and its own graph. The server now reports each interface and each running container (`metrics` carries a `links` list; read from `/proc/net/dev` and `/proc/<pid>/net/dev`), so the server needs the new `ht` (the window says so while it waits).

## 0.3.12
- Speed: while a job runs the window redraws for the clock once a second (it was about eight times a second); what the job reports still shows at once.
- **Windows:** "Remember" now keeps a server password in the Windows Credential Manager (through PowerShell; the values travel in the environment of that one process, never on a command line), like the Keychain on a Mac. It compiles for Windows and the script is written to the API, but it has not been run on a real Windows yet.
- **Databases** card on Services: PostgreSQL and MySQL/MariaDB found on the server, whether they run, the version, open connections of the allowed number, and the size of every database as bars. Reading only, through the local socket as root. `ht databases`.
- **History for days:** a switch on Monitoring starts a timer on the server that takes a light reading a minute (processor, memory, fullest disk, load) into `/var/lib/hosttuner/trend.csv` and keeps eight days; the window draws 6 hours, a day or a week from it, also when it was closed meanwhile. `ht trend on|off|status|read`. Graph colours are softer.
- **Compare servers, deeper:** with exactly two servers ticked, the comparison also lists the services and ports that run on one and not the other, failed services, the firewall and the kernel settings that differ.
- **Rolling update:** on the page for several servers a button updates them one by one, each after the list was shown and confirmed once; the next server starts only when the one before finished well, and a failure stops the line.
- **Follow** on the Logs tab: with it on, the log is read again every three seconds (search and the marked-only filter keep working on each new reading).
- **Image vulnerabilities** on the Containers tab: lists the images of the containers and scans one with Trivy (run as a container, nothing installed): critical and high counts, how many have a fix, the worst thirty with package, version and fixed version. `ht images list|scan IMAGE`.
- Speed: a window nobody is looking at (not the active one) with nothing running checks for news every two seconds instead of twice a second; tabs fade in a little faster.
- **Automatic security updates in one button** on the Updates tab: installs `unattended-upgrades` when missing and switches the daily run on (never reboots); a second button takes our setting away. `ht autoupdates status|on|off`.
- Softer, pastel colours in the HostTuner theme: text a little dimmer, accent, red, yellow and green all muted.
- **Notice of changes:** the alerts timer now also says when a new login user, a new SSH key (any `authorized_keys`) or a new listening port appears. The first round is only the baseline, so nothing is sent for what was already there. A box on the Alerts tab switches it off; `"changes": false` for `ht alerts`.
- Flat tinted cards on Monitoring, Overview and the several-servers page too; the open tab on the rail fades in when it changes.
- Softer corners everywhere: inputs, menus and dialogs follow the rounder buttons (radius 8 and 12), small rounded boxes brought to the same radius as cards.
- Figures with a share (Diagnosis) are rings like on Monitoring; lists of processes use rows of name, thin bar and figure (`ui::bars`); the server list is a little narrower.
- Buttons are contour pills everywhere (one helper, `ui::pill`); cards are flat tinted areas without frames; notices have a tint and no frame.
- Layout after the reference picture: the tabs are a narrow rail of one-colour icons (names in tooltips) at the left edge, the open tab a solid accent block across the rail; then the server list, then the page. Tab heads use the accent colour and a thin title. The HostTuner theme is now neutral charcoal with a teal accent (pick it in Settings → Appearance if another theme is chosen).
- Top bar: icon buttons with tooltips (support, servers side by side, search, settings, sign out); status bar with a live dot and a quiet line; server list with an accent edge on the chosen server and round status chips; one weight scale everywhere (no bold, medium for labels, light for figures), one corner radius for cards.
- Redesign after the reference picture: page titles large and thin with a quiet line of facts under them, the active tab as a solid accent block with dark icon and text, lighter weights for headings and figures, cards with a hair border and no shadow, wider spacing; the four figures on Monitoring are now rings with the value in the middle.

## 0.3.11
- **Swap** on the Disk tab: what there is, a swap file of a suggested size (or 1, 2, 4 GiB) that stays after a reboot, and removing that file. Only the file HostTuner made is ever touched. `ht swap status|create|remove`.
- **fail2ban** on the Access tab: install and switch on the SSH jail (five failures in ten minutes, a ban of an hour), who is banned, let one address out, remove our settings. `ht fail2ban status|on|off|unban`.
- **Add servers from `~/.ssh/config`:** a button at the top of the server list takes the plain entries (host, user, port, key) and skips those already there, those with wildcards and those through a jump server.

## 0.3.10
- Monitoring starts with four large light figures with a thin meter each (processor, memory, disk, load), coloured by how full they are, before the graphs.
- On the page for several servers a long log shows its last twelve lines and says how many are hidden, instead of running out of the card.

## 0.3.9
- **Sign-in page** rebuilt in the manner of the sample: a slanted edge with a teal rim light, an isometric server stack with a glowing cube and floating notices on the left, the form on the dark side with icons inside the fields, an eye to show the password, a round teal button, "remember me" and "forgot" on one line. The lines of the form come in softly.
- **New default look "HostTuner":** deeper charcoal, thin soft borders, teal accent (older choices stay in Settings; whoever had picked a theme keeps it). Cards are rounder with a quiet shadow and small capital titles.
- A tab now fades up when it is opened.
- The Mac build no longer tries to update `rustup` itself.

## 0.3.8
- The sign-in picture is new: a glass window of the program with a dashboard, a chart and floating notices, over a deep violet-blue glow with fine dots; the form stays on its glass card.
- The result card of each server on the page for several servers has a header (state, name, address, Open), tiles with the numbers of problems, warnings, security updates and reboot, and one-line findings.
- A new category is made in a proper card: title, a full-width field, Cancel and Done, with room around.

## 0.3.7
- The server list has no tick boxes and no row of coloured labels any more: a server is a name, an address and one label with the worst of what is known. Ticking is a mode (the tick button at the top); the edit and menu buttons of a row appear when the pointer is over it.
- The page for several ticked servers is built in groups (checks, updates, fixes, software) with equal buttons and plain names of the fixes, the names of the servers at the top, and result cards side by side.
- On the sign-in page the lines on the left come in one after another.

## 0.3.6
- New sign-in page: a new picture runs behind the whole window and the form sits on a card of frosted glass on the right, with no dark stripe; the card slides in.

## 0.3.5
- The server list is a real list now: each server is a card with its name, address and coloured labels (problems, security updates, reboot), groups show their count, and the pointing hand is only over what can be pressed, not over the whole list.

## 0.3.4
- **Look:** blocks no longer have the coloured stripe on the left; notices are rounded boxes with an icon. The server list groups with their count and room between them. The Overview "System" card shows the firewall as a status and a table of rules instead of raw `ufw` text, with sections for network and ports. The SSH settings are a list with plain names, a colour for safe or risky values and a line of what each means.
- **Access:** users and SSH keys can be deleted. A user goes with or without their home folder (the folder is packed first); a key is found by its fingerprint. The last way in, your own account, system accounts and the only `sudo` user are protected, and what was removed is kept in `/var/backups/hosttuner/removed`. `ht account remove|remove-key`.
- **Backups:** the tab says where the archives are kept (`/var/backups/hosttuner`), shows name, date and size in aligned columns with the total, and can delete an archive or an unpacked folder (`ht backup delete`). The next run shows without the English weekday.
- **Kernel:** the tab is now seven steps with a status on each: check, choose a template and your own name, build here in the background (lowest priority, one core left free, sources checked by signature), measure the old kernel, install beside it, one trial boot, measure the new one, decide. The decision makes the new kernel the default only when the measurements prove it better; otherwise the old one stays the default and the candidate can be removed (`ht kernel build|build-status|build-stop|baseline|decide|remove|state`). Templates now exist for website, database, file server, blockchain node and low latency; kernels are named `-ht-<name>` (older `-tw-` ones are still recognised).
- **Templates:** the website template also looks at the network and interrupts (read only); a test keeps every template runtime-only, with source, risk and a reason written out.
- **Terminal** fills the window down to the bottom.

## 0.3.3
- The window updates itself on Linux and Windows too, as it did on a Mac: it downloads the archive of the new version, checks it against `SHA256SUMS`, replaces the program and the server files in the folder it runs from, and starts again. It needs the folder of an unpacked release that you may write to; a build from the sources or a package manager install only shows the strip and opens the releases page. On Windows the old program file is removed at the next start.

## 0.3.2
- Folders on servers and on your computer now carry the new name: `/var/lib/hosttuner`, `/etc/hosttuner`, `/var/backups/hosttuner`, `/usr/local/lib/hosttuner`, `/var/log/hosttuner`, and the settings folder of the window. The first run moves everything over once and leaves the old name as a link, so rollbacks, backups, timers and older copies keep working. Saved passwords in the keychain are found under the old name and moved on first use.
- Where `ht` is installed in `/usr/local/bin`, the old `tw` there becomes a link to it, so timers made by older versions run the new program.
- Files written by the program say "HostTuner"; the ones written before are still recognised as its own.
- The full-screen terminal program has a Schedule screen on `R`: timers (run now, switch off or on) and cron jobs.
- Your own command on every ticked server (and so on a whole category): type it or take one of the kept terminal commands, confirm with the list of servers, and read the output under each server. `ht exec` on the server.

## 0.3.1
- The first build of 0.3.0 failed on the window's file name, so 0.3.0 was never published; this is the same content.

## 0.3.0 (not published)
- **New file names:** `HostTuner-<version>-<system>-<GUI|TUI>-<processor>`, for example `HostTuner-0.3.0-windows-GUI-x86_64.zip`, `HostTuner-0.3.0-linux-GUI-x86_64.tar.gz`, `HostTuner-0.3.0-macos-GUI-arm64.dmg` for the window and `HostTuner-0.3.0-linux-TUI-x86_64` / `-aarch64` for the terminal program on servers. Versions 0.2.8 and older look for the old names and will not offer this one: download it by hand once.
- **New commands:** the terminal program is `ht` (was `tw`) and the window is `htc` (was `twc`). On a server, copy the new file to `/usr/local/bin/ht`. Timers made by older versions still run the old `/usr/local/bin/tw`; turn alerts or the daily check on again to move them to `ht`. Folders and markers on servers keep the old name, so undo data and saved settings stay valid.
- The schedule tab lists all timers with one call to the system instead of one per timer.
- New "Schedule" tab and `tw timers`: systemd timers (next and last run, run now, switch off or on) and cron jobs, with adding a job and removing the ones added here.
- The GitHub project is now called HostTuner; the old address keeps forwarding.
- The program is now called **HostTuner** (it was Tunewright, a name others use too). The commands stay `tw` and `twc`; folders and files on servers and saved settings keep the old name, so nothing has to be moved.
- The edge of the sidebar is a hairline with a quiet grip that fades in under the pointer, no longer a blue bar.
- A button to reboot the server where a reboot is asked for (`tw reboot`).
- Upgrading everything also installs kernels that need new packages; nothing is removed.
- A long confirmation scrolls and its buttons stay in sight; an applied fix says so and can be undone.
- A hand pointer over what can be pressed; thin scrollbars that fade away.
- The window code of the tabs is split into one file per subject.
- New "Sites and certificates" tab and `tw web`: the sites of Nginx and Caddy, days left on certificates, renewing one, adding a site with its certificate.
- Docker Compose: restart a project, update its images, edit its file; a change that does not come up is taken back. Also `tw compose`.
- Backups can send a copy to another server over SSH or to an S3 bucket, and put dumps of PostgreSQL and MySQL (containers too) into each archive.
- New "Processes and ports" tab and `tw system`: the busiest processes, listening ports with a mark for those open to the network, and stopping a process.
- Buttons and boxes of one height on every tab.
- Faster window: it no longer looks for the server programs on disk and copies all its data many times a second.
- Terminal: drawn cell by cell (coloured prompt segments join without gaps, icons come from an installed Nerd Font), a proper tab strip with titles, and expanding over the whole window with ⌘⏎.
- Terminal: several tabs, text marked with the mouse and copied, your own commands as buttons, size with ⌘+ and ⌘−. Fixed: it showed the usage of `ssh` instead of connecting.
- Alerts: an Alerts tab and `tw alerts`: the server checks disk, memory, failed services, certificates and SSH logins every few minutes and writes to Telegram or e-mail, also when things are back to normal.
- Settings: eleven colour themes, fonts and sizes for the interface and for the terminal, editor and logs; updates checked automatically or on request; a page for supporting the project.
- A newer version is shown in a strip with Update and Later, on every system; a Support button with a dollar sign in the header.
- A Terminal tab: a shell on the server inside the window, with colours, full-screen programs, paste and scrollback.
- A menu bar (the system one on a Mac) and a Settings window with categories: language, text size, background checks, server programs, about. The chosen language is remembered.

## 0.2.8
- macOS: the app says why it needs the local network, so that servers at home can be reached once allowed.
- Categories in the server list: make, rename and delete them there; drag servers into them (ticked ones move together) or use the row's ⋯ menu.
- Services: the buttons stand in columns, and the scrollbar no longer covers them.

## 0.2.7
- The window now comes for Windows too (64-bit). It is new there and uses the system OpenSSH; passwords are not remembered between starts on Windows.
- Files tab: controls of one size, grouped in two blocks.
- The file editor colours the syntax and numbers the lines; system files open in it too, read-only.
- Fixed: a long tab description ran past the edge; the Files tab showed a raw key under its name.
- Logs (journal, services, containers, what has failed) mark errors and attacks red and suspicious lines yellow; the journal counts them and can show only those.
- Fixed: the client's own check whether sudo needs a password no longer writes "a password is required" into the server's journal when a password is saved.
- Files tab: download, edit, copy, move and delete buttons on every row; tick several to do them together (a folder or several files download as `.tar.gz`); text files can be edited, the version before is kept in `/var/backups/tunewright/edits`; search in the folder, new file. Folders already seen open at once, and nothing jumps under the pointer.
- Much faster: what only reads now runs side by side on a server (before, everything waited in one line), answers show as soon as they arrive, and the SSH connection is kept for ten idle minutes.
- Fixed: cleanup, folder deletion, firewall rules and container removal reported "the server's answer could not be read" although they had worked.
- New Files tab in the window, `tw files` and the F screen of `sudo tw`: browse folders, view, upload, download, move, copy, delete, permissions and owner. System files are shown only; every change asks for its typed word.
- Opening a server reads all its tabs at once behind one progress bar.
- Faster tasks: what is sent to the server is compressed, and `tw` is sent once per version, not before every task (a root-only copy stays in `/var/lib/tunewright/bin`).
- Checks that waited for each other now run side by side: removal preview, disk analysis, containers, access.

## 0.2.6
- Removing a program takes only it and what became unused because of it. Before, every unused package went with it (old kernels too), and the removal was refused.
- Refreshing the package lists no longer fails over one third-party repository: it is named, and an out-of-date signing key can be renewed (`sudo tw updates fix-keys`, or a button).
- Services: every system service with start, stop, restart, start at boot and its log. SSH and the network cannot be stopped.
- People: users and groups, new users with an SSH key (which can be made on your computer), switching off, folder permissions. TUI screen N.
- Every tab and TUI screen says what it is for.
- Passwords can be remembered in the system keychain.
- Disk cleanup columns line up; readable badges.
- Linux: the window opens (0.2.5 ran without showing one).
- Release files are named alike: `Tunewright-<version>-<server|window>-<system>-<processor>`.

## 0.2.5
- First release with the window for Linux (x86-64). No Mac disk image in this release: build it with `packaging/macos/build-app.sh`.
- What ate the disk: open folders one inside another and delete data (system folders and login keys are refused). Large logs that nothing rotates get a daily rule, removable again.
- What has failed: services and containers with their last log lines and a restart button; the overview counts them and the background check notifies of a new one.
- CIS findings that can be undone (kernel settings, file permissions) have "Fix" and "Put back".
- Backups: a tab for nightly archives of chosen folders, a check that the newest unpacks, and a restore into a folder of its own. They stay on the same server.
- TUI: screens for cleanup (C), CIS check (B), updates by CVE (V), what has failed (X), large logs (L), backups (K) and folders (T).
- The window is built for Linux too: `packaging/linux/build.sh`.
- Containers are grouped by application (compose project), each group folding, with its CPU and how many of its containers run.
- The tabs of a server stand in a column of their own, in four groups. The overview lists what to do, each line leading there. Disk shows a ring of what fills the system disk. Waiting says what is being waited for.
- The bell is a menu that says what the background check is; the score history is a bar per check, or one line when it never moved.
- Disk: the cleanup analyses fourteen kinds (apt cache, unused packages and old kernels, journal, old and very large logs, container logs, crash dumps, old temporary files, user caches, old snap revisions, Docker cache, images and stopped containers), shows what exactly would go, and cleans the ticked ones after the word CLEAN. Docker volumes are never touched. "Big folders" also lists files over 100 MB. `tw clean` takes several kinds.
- Mac window: the server list is resized by dragging its edge (double click for the usual width); icons instead of emoji in the header and buttons.
- Updates: "Sort by CVE" reads the changelogs of the waiting security updates and puts first what is already used in attacks (CISA KEV catalogue), then urgency and number of CVEs. `tw updates cve`.
- Security: a CIS check, a selection of common recommendations (SSH, kernel settings, file permissions, accounts, services), also a section of the full report. Not the full benchmark. `tw compliance`.
- The report can be saved as PDF as well as HTML.
- History and notifications: every check is remembered (a score graph on the Overview); a 🔔 button in the header sets a background check every 15 min, 1 h or 6 h and a notification (a toast, and one of the system) when the score fell by 5, a new problem appeared, a reboot became necessary, or a certificate has 14 days left.
- Websites watched from this computer (in the Summary): status, time and the days left of the certificate; a notification when one stops answering. Servers side by side in a table, differences marked.
- Containers show their compose project and the room Docker's own storage takes.
- Access tab: who can log in (accounts, sudo, passwords, SSH keys by fingerprint), the effective SSH settings with risky values marked, failed logins by address, fail2ban, recent logins, and the firewall with allow/deny/remove of one port after typing FIREWALL (the SSH port is never closed). `tw access`, `tw firewall`.
- Disk tab: file systems, what can be cleaned and how much it frees (apt cache, journal, dangling Docker images, build cache; each after typing CLEAN), old kernels, big folders on request (lowest priority, skips Docker), SMART health, timers and cron, backup tools. `tw disk`, `tw clean`.
- Kernel tab: the read-only checks, the state of a candidate kernel and the templates. Building and booting stay in the console on purpose.
- Diagnosis: network tools run from the server (ping, dig with a record type, whois, route, port check, the certificate of a site, HTTP timing by stage, iperf3); a missing program can be installed from the same place. `tw nettool`.
- Containers: "Delete…" shows what belongs to the container (its volumes, its image, bind folders) and removes it with its own volumes and its image on request; whatever another container uses stays. `tw docker plan|remove`.
- The report can be read in the program (rendered Markdown that scrolls and folds), not only saved. Real scrollbars on the page, the server list and the logs.
- Programs: how a program that is not the apt package of its name got there is found out (another apt package, snap, files by hand in /usr/local) and shown; it can be uninstalled that way after typing REMOVE. Groups are folded (the first is open).
- Containers: a compact table with a filter (all, running, stopped) and a search; logs open under the row, scroll inside and collapse. Fix: log lines were squeezed instead of scrolling.
- Overview: segmented score bar and facts about the server in the head, ports with their programs coloured by reach, blocks rebuild at a narrow window. Security: a fix is one line until opened.
- Journal tab (errors, warnings, everything; by period and service; search), certificates (days left) and listening ports with their programs on the Overview, a summary of all servers, and one head (icon, name, purpose) on every tab.
- Fix: icons that were not in the default set (stethoscope, database, blocks, zap and others) were blank; the window now carries the whole icon set.
- Fix: update list badges stand in one column; text no longer runs out of the optimization cards.
- Fix: `build-app.sh` rebuilt the Linux `tw` only when none existed, so a second build put an old `tw` into the app ("unrecognized subcommand docker/metrics"). It is rebuilt every time now.

- The window opens with a registration (once) and a sign-in (every start): a login and a password kept only as a salted Argon2id hash in `account.json` on this computer, then the program fades in. Three wrong answers in a row slow the next tries down.
- Security score (0-100) in the overview, with the change since the last check; `tw audit` prints it too.
- Dialogs: one style of field labels, a line above the buttons.
- Sign-in screen with a drawn picture (`cargo xtask art`) and a "Remember me" box: a random token, its hash in `account.json`, the token itself in the Mac keychain (a private file elsewhere). "Quit" signs out.
- Overview rebuilt: score, four doors to the tabs, problems first, notes folded. "Tuning" became "Optimization" with template cards.
- Programs: an Install button on every row, a Sysadmin, Storage and hardware and Backups catalogue. A program found by its own name counts as installed (Docker from `docker-ce`); such programs are never installed twice or removed by Tunewright.
- The hypervisor is named (KVM, VMware, Hyper-V …, with the hosting company) from `systemd-detect-virt`, `lscpu` and DMI; containers are named too.
- Monitoring tab: live graphs of CPU, memory, network, disk, load and connections, read every three seconds over SSH while the tab is open (`tw metrics`).
- Containers tab: state, CPU and memory per container, logs, start, stop and restart one container after a typed word (`tw docker`).

## 0.2.4

- Release builds for the Mac run on the macos-15 runner (macos-latest was never given to us).

## 0.2.3

- The self-update picks the highest published version, not GitHub's "latest" (which is the release made last).

## 0.2.2

- Mac window updates itself: it looks for a newer release after the start and every six hours, downloads the disk image, checks it against the release's `SHA256SUMS`, and shows a button "Update to X and restart" in the header. A click puts the new application in place of the running one and starts it again (not while a task runs on a server). Only a copy that runs from an application folder does this; `TWC_NO_UPDATE=1` turns it off.

## 0.2.1

- Same as 0.2.0 (0.2.0 was not published: the lock file of the window was behind).

## 0.2.0

- Mac window, redesigned: new application icon (drawn by `cargo xtask icon`, in Rust); buttons in the accent colour and no longer stretched across the window; the overview shows figures in colour, groups the network interfaces and ports instead of listing hundreds of them; security fixes as compact cards with the preview folded; the tuning steps as a stepper; progress and results of installs in cards.
- Results of apt runs show the figures (upgraded, installed, removed, errors) and the lines that matter in colour, and the full log is folded away until asked for. A failed apt run now includes the end of its log in the error.
- Programs: "Uninstall" removes a program from the catalogue with its settings and the dependencies nothing else needs (`apt-get purge --auto-remove`). It shows the whole list first, asks for the word REMOVE, refuses to touch sudo, SSH, systemd, apt or kernels, and cannot be rolled back. New: `tw programs preview-remove` and `tw programs remove`.
- Tabs fill themselves the first time they are opened (reading only); fixes' texts are shown in the language of the window.

## 0.1.6

- Mac window: ⌘1…⌘0 switch tabs, ⌘R checks the server, "Check all" in the palette, the status bar shows the selected server and when it was checked.

## 0.1.5

- Mac window: the Updates tab says that the list comes from the last check; docs describe the tree, the palette and the shared connection.

## 0.1.4

- Mac window: servers as a tree with folding groups; editor-style tabs; command palette (⌘K or the button); the list of updates opens at once from the last check and is a virtual list (only visible rows are drawn), as are long tables.

## 0.1.3

- Mac window: audit findings are shown in the language of the window, with the explanation under them; action buttons and long values no longer run off the right edge; a status bar at the bottom.

## 0.1.2

- Faster: commands to one server share a single SSH login for two minutes (except "confirm from a new session"); the security list no longer reads the whole sshd log; the window is redrawn only when something changed; long tables show the first 120 rows.
- Mac window: Zed One Dark colours, denser panels, narrower sidebar.

## 0.1.1

- Mac window: text is drawn (the text system was off); with a key login the sudo password field says that it is needed when sudo asks for one, and that error is shown in the language of the window.

## 0.1.0

First release candidate.

- `twc`: a window for macOS (GPUI, as in the Zed editor; its own Cargo workspace in `crates/client-gui`) that checks, updates, installs programs, fixes and tunes one or several servers over the system `ssh`, with an application icon (docs/client.md). It replaces the first version, which showed a local web page.
- `tw overview --json`, `tw updates`, `tw programs`, `tw services`, `--json` for `plan`, `apply`, `fix list` and `fix apply`, `tw apply --expect`.
- The automatic-undo timers keep their own copy of `tw` until disarmed, so they work after a temporary binary is removed.
- `tw diagnose` also reports container CPU use and CPU-limit throttling, the connection tracking table and dropped incoming connections; the full report includes the diagnosis.
- `--json` for `tw scan` and `tw audit`; `--fail-on-problem` makes `audit` and `diagnose` exit with code 2.
- `tw rollback <id> --only <setting>`: undo one setting of a transaction and keep the others.
- `tw diagnose`: read-only bottleneck diagnosis (CPU, steal, memory pressure, disk IOPS and wait, TCP retransmits, dropped packets, soft interrupts, context switches, top processes, connect time to a peer), as text or JSON, with exit code 2 on request.
- `tw report --full`: one report with the server, audit, plan, latency review and measurements, as Markdown or a self-contained HTML page (`-o report.html`).
- Read-only: `tw scan`, `tw plan`, `tw audit` (SSH, firewall, updates, permissions, open ports, services), `tw node`, `tw kernel check`.
- Guided wizard (`sudo tw`) and `sudo tw run`: nine steps with typed consent, charts and a text analysis of before/after measurements.
- Profiles: `web`, `low-latency`, `database`, `files`, `validator-base`, `ethereum-node`, `common`. Settings that need evidence (swap pressure, NVMe, a running database or file service, bare metal) stay off without it.
- Transactional apply with a journal, rollback, an auto-rollback timer for network settings and a lock against parallel runs.
- Benchmarks: five runs, median and range, p95/p99, a 3% "no difference" band, JSON and Markdown export.
- Ethereum node scan: read-only, loopback-only RPC, never reads keys or keystores, never starts or stops clients.
- `tw fix`: SSH root login off and SSH password login off, each with a preview, a persistent rollback timer and confirmation from a NEW session. Password login is never turned off before a key login is seen in the log.
- `tw kernel`: build script for a separate machine, side-by-side install, one trial boot, measurement on the candidate, promote and revert. Tunewright never builds a kernel or reboots the server.
- TUI: step gauge with gradient, Nerd Font icons (plain fallback with `i` or `TW_ICONS=plain`), animated measurement, view tabs, change-per-metric diagram, help overlay.
- Static `x86_64-unknown-linux-musl` binary with a SHA256 checksum.

Known limits: see the "Limits" section of the README.
- TUI: the server check runs in the background with a progress checklist; the start screen shows a "This server" card; the plan is shown as a verdict card, plan details and a security audit card; step numbers follow the real order.
- VM tests: `cargo xtask vm <distro> smoke|release|fix|kernel` (Rust, QEMU snapshots, SSH retries). The matching shell scripts were removed.
- `tw latency`: read-only latency review with ready-to-copy GRUB parameters that Tunewright never writes.
- `tw plan --dry-run`, `tw apply --consent/--config/--dry-run`: unattended apply with explicit consent words and a pinned plan.
- `tw report --full`: one Markdown report; `tw profile check`: validate a custom profile.
- New fixes: `firewall-ufw` (allow what listens now, rollback timer) and `auto-updates-on`.
- Release checksum signing with `tests/sign.sh`; CI runs clippy and builds both static binaries.
