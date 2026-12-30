# HopRe

[Tiếng Việt](README.md) | English

Monitors traceroutes to many targets at once, on Ubuntu and Windows. When your provider changes the route, the old and new routes are shown side by side, with latency and packet loss before and after the change.

When something goes wrong, the program tells you on screen, through Zalo or Telegram. Graphs of an hour, a day or a whole month can be exported as an image to send to your provider.

For a Linux server without a screen there is [`hopre-cli`](#running-on-a-linux-server), which runs in the background and is controlled from the command line.

Before 0.7.0 the program had a different name. HopRe moves the history and settings of the old version over the first time it opens. Close the old version first and do not open it again after that, because it would start an empty history.

![Main window](docs/en/main.png)

## Switching to English

HopRe starts in Vietnamese. The language can be changed at any time, the history is kept and the choice is remembered.

- **With a window:** click **English** at the bottom of the left column. It changes at once.
- **On a server:** install with `sudo ./install.sh --lang en`, or run `hopre-cli lang en` later.

Alerts sent through Zalo and Telegram, HTML reports and exported images use the same language. To export a report in another language, choose it next to **Report language** in the export window, or add `--lang vi` to `hopre-cli report`.

## Running on Windows

Copy one of the two files to the machine and open it. There is nothing to install and no administrator rights are needed.

| Machine | File |
|---|---|
| Windows 10, 11, 64-bit | `HopRe.exe` |
| Windows 7, 8, 8.1, or 32-bit Windows | `HopRe-Win7-32bit.exe` |

If you are not sure which one you have, use the second file: it runs on Windows 7 to Windows 11. Both files have the same features and share the same history. The only difference is that the second one does not support screen readers.

The files are not digitally signed, so Windows may show *Windows protected your PC* the first time. Click **More info**, then **Run anyway**.

Keep the file in a folder of its own rather than opening it in *Downloads*. Windows also loads `.dll` files that sit next to a program, and *Downloads* is where unknown files easily end up.

The program draws with the CPU, so it needs no graphics card or driver. It also works on old machines, virtual machines and over remote desktop.

If it still does not open:

- Try `HopRe-Win7-32bit.exe`.
- Right-click the file and choose **Properties**. If there is an **Unblock** box, tick it and click **OK**.
- Check whether your antivirus blocked or quarantined the file.
- In Task Manager, end `HopRe` if a hidden window is still running. Old versions are called `PingPlotter Advanced`.
- Send `%LOCALAPPDATA%\hopre\khoi-dong.txt` to the author. It holds the Windows version, each step of starting up, and the error if there was one. It is written in Vietnamese. If the file does not exist, Windows has not let the program run at all.

When you pass the program on, include `GIAY-PHEP.txt` (the licences), as the libraries inside require.

Both `.exe` files are built on Ubuntu. You need Rust as for the Ubuntu version below, and two more packages:

```bash
sudo apt install gcc-mingw-w64-x86-64 gcc-mingw-w64-i686
scripts/build-windows.sh         # makes dist/HopRe.exe
scripts/build-windows7.sh        # makes dist/HopRe-Win7-32bit.exe
```

## Running on Ubuntu

You need Rust 1.95 or later (install it from [rustup.rs](https://rustup.rs)) and the `build-essential` package.

```bash
cargo run --release
```

The first build takes a few minutes. The program does not need sudo. If your desktop uses X11, also install `libxkbcommon-x11-0`.

To open it from the application menu, run `scripts/install.sh`. The script only copies three files into `~/.local`; undo it with `scripts/install.sh --remove`.

## Running on a Linux server

`hopre-cli` measures around the clock as a service, without a screen. It keeps running when you close SSH or restart the machine. The program needs no libraries, so it works on most Linux distributions, including old ones such as CentOS 7 and Ubuntu 16.04.

| `uname -m` prints | Package |
|---|---|
| `x86_64` | `hopre-cli-0.9.0-linux-x86_64.tar.gz` |
| `aarch64` | `hopre-cli-0.9.0-linux-aarch64.tar.gz` |

```bash
tar xzf hopre-cli-0.9.0-linux-x86_64.tar.gz
cd hopre-cli-0.9.0-linux-x86_64
sudo ./install.sh --lang en
```

Log out and back in, and from then on the commands work without `sudo`. To let another account use them, add it to the `hopre` group: `sudo usermod -aG hopre NAME`.

```bash
hopre-cli add example.com 1.1.1.1       # monitor more targets; -6 to measure over IPv6
hopre-cli list                          # all targets
hopre-cli watch example.com             # hop table, updated every second
hopre-cli changes example.com           # old and new routes side by side
hopre-cli alert example.com slow 100    # alert when latency is over 100 ms
hopre-cli alert example.com tcp:443     # watch a port
hopre-cli bot link telegram             # send alerts through Telegram, or zalo
hopre-cli report --day --ago 1          # HTML report of yesterday; add --csv for the raw numbers
hopre-cli lang en                       # change the language
hopre-cli help                          # all commands
```

- Alert rules, route change detection and reports are the same as in the version with a window. This version does not export PNG images or show notifications on screen.
- Reports are saved in the current folder and belong to whoever ran the command.
- The service runs as its own account, `hopre`, not as root. If the system does not let that account send pings yet, the installer adds the `hopre` group to `net.ipv4.ping_group_range`, in `/etc/sysctl.d/60-hopre.conf`.
- The history and bot tokens are in `/var/lib/hopre`. They are not shared with the version with a window.
- To upgrade, unpack the new package and run `sudo ./install.sh` again; the language stays as it was. To remove: `sudo ./install.sh --remove`. The history is kept.
- If the service does not run, see why with `sudo journalctl -u hopre`, or `sudo cat /var/log/hopre.log` on Alpine.
- It also works without installing: run `./hopre-cli run` in one terminal and the commands in another. The data is then in `~/.local/share/hopre-cli`.
- Sending alerts needs the `ca-certificates` package. Most Linux distributions already have it.

Building the two packages from source needs Rust and [zig](https://ziglang.org/download): run `scripts/build-cli.sh`, and find them in `dist/`.

## Reading the screen

| You see | It means |
|---|---|
| Amber diamond | The route changed. Click it to compare before and after |
| Red bar under a graph | Packet loss |
| Red bar in the hop table | The loss continues all the way to the target, so it is real |
| Grey bar in the hop table | Only that router answers fewer pings; the connection is fine |
| Hollow circle | The hop does not reply |

- Click a hop to add or remove its graph. **All hops** shows every hop at once, on the same time axis and ms scale.
- Click the hop name above a graph to switch it to another hop, or to hide that graph.
- Click **Route changes** in the right corner of a graph to hide or show the change marks on that graph only.
- **Compare two moments** puts two markers, A and B, on the graph. Drag them to any two times to compare the routes.
- The period goes from 10 minutes to 30 days. With **Custom** you type both ends, such as `26 Dec 2026 08:00`, `26 Dec` or `8:30`. The ‹ and › buttons go earlier or later.
- Right-click a hop to copy its address or host name.

## IPv6

Type an IPv6 address into the add box and it is measured straight away. For a domain name, choose how to measure with the buttons under the box:

| Choice | Measures over |
|---|---|
| **Auto** | IPv4, or IPv6 if the domain name or your network only has IPv6 |
| **IPv4**, **IPv6** | Exactly that one |
| **Both** | Adds two targets, to see whether the IPv4 or the IPv6 route is better |

A target measured over IPv6 is named like `example.com (IPv6)`. Addresses that are too long are shortened in the middle; hover over one to see it in full.

## Overview

![Overview page](docs/en/overview.png)

Open **Overview** at the top of the left column to see all targets at once, one card each. The numbers cover the last 10 minutes and start again when the route changes. You can choose 1 to 4 columns, depending on how wide the window is.

| Colour | Latency | Packet loss |
|---|---|---|
| Green, *Good* | Below half the limit | None |
| Yellow, *Watch* | From half the limit | Some, but below the limit |
| Red, *Poor* | At the limit | At the limit |
| Grey, *No reply* | Does not reply | Everything is lost |

The limits are the latency and packet loss set for each target on the **Alerts** page, 150 ms and 10% to begin with. They are used for the colours even when the alert is off.

- Uncoloured cell: only that router answers pings rarely or slowly. The hops after it are fine, so the connection is not at fault.
- Click a hop and the bar graph under the card shows that hop; click again to go back to the target. Full-height light red bars are lost packets.
- Purple hops changed in the last 24 hours. Use **Route changes** to hide these marks or to see changed hops only. **Reset marks** only marks changes from that moment on; the history is not touched.
- Click a route change in a card to compare before and after. The three-dot button has pause and export.
- **Two-row mode** hides the left column and shrinks the cards to fit two rows, handy for a big screen that stays on all day.

## Comparing 2 to 5 graphs

![Compare graphs page](docs/en/compare.png)

Open **Compare graphs** in the left column and choose how many: 2, 3, 4 or 5. Each graph has two menus, for the target and the hop, so you can compare several targets, or several hops of one target.

The graphs share a time axis and an ms scale, so you can see at a glance whether routes slow down together. Hover to read all graphs at the same moment. Click a route change mark to open that target with the routes before and after the change. The layout is remembered for next time.

## Exporting images, HTML reports and CSV

![Exported image](docs/en/exported.png)

The **Export report** button is on the page of each target, on the compare page, and in the three-dot menu of each card on the overview. The image holds the graphs that are open, packet loss, outages and route changes.

1. Choose **Hour**, **Day**, **Month** or **Custom**. The ‹ and › buttons go back and forward by one hour, day or month.
2. Click **Save image**, **Save HTML** or **Save CSV**. Files go to the `HopRe` folder in your pictures folder and never overwrite older ones.

| Kind | What is in it | Use it for |
|---|---|---|
| PNG image | Exactly the preview | Sending quickly by chat or e-mail |
| HTML page | Which hop the loss starts at, graphs you can hover over, the hop table, every route change and outage | Sending to your provider, printing. One file that opens without a network |
| CSV table | Every measurement of every hop, one file per target | Your own calculations in Excel or other tools |

The columns in the CSV file are `time`, `host`, `hop`, `address`, `rtt_ms`, `lost`, `sent`, `min_ms`, `max_ms`. The hop `dich` is the target itself; the columns and this word are the same in both languages. Each row is one measurement (`sent` is 1). When the period has more than 1,048,575 rows, the most Excel can open, each row is one minute instead: `rtt_ms` is the average and `lost` the number of lost packets. Measurements older than 7 days are also per minute only. Several months can still go over the limit, in which case export one month at a time.

Numbers in the CSV use a decimal point. If Excel on your machine uses a comma, open the file with **Data > From Text/CSV** and choose *English (United States)*, or the numbers will be misread.

A report only covers the time the program was measuring. For a full month, the program has to run for the whole month.

## Alerts

![Alerts page](docs/en/alerts.png)

Open **Alerts** at the top of the left column and choose what to report for each target. Lost connections and route changes are on from the start.

| Alert | Starts | Ends |
|---|---|---|
| Down | A target that was answering pings is silent for 3 measurements in a row | It answers again |
| Route | See *When a route change is reported* below | |
| Latency over | The average of the last minute is above the limit | Below 90% of the limit |
| Loss over | The loss rate of the last 5 minutes is above the limit | Below 90% of the limit |
| TCP port | 3 failed connections in a row | It connects |
| UDP port | Refused 3 times in a row, or a port that used to answer is silent 3 times in a row | It answers, or is no longer refused |

- Ports are checked every 10 seconds. For TCP the program connects and disconnects at once, so these connections appear in the log of the server.
- A silent UDP port is not necessarily broken, because many services do not answer unknown packets. Such a port is shown as unknown and is not reported. Ports 53, 123 and 3478 are asked in proper DNS, NTP and STUN.
- Each problem gives one message when it starts and one when it ends, with how long it lasted. When several targets fail together, they are put into one message.
- If a target keeps going up and down, Zalo and Telegram messages become less frequent, down to one every 15 minutes. The next message tells everything since the last one.
- When the network is down, messages wait until it is back, for up to 24 hours, even if you close and reopen the program. A message always gives the time the event happened.
- Messages only hold the target name or address, the event and the time. They do not hold the name of your machine or your user name.
- Every event is written to the **Log** at the bottom of the page, even if it is not sent anywhere.

### Connecting Telegram

1. In Telegram, send `/newbot` to *@BotFather* and follow the steps. It gives you the token of the bot.
2. On the **Alerts** page, click **Connect bot** on the Telegram row and paste the token.
3. From the account that will receive the alerts, send any message to the bot. When the name of that account appears, click **Send to**.
4. Click **Send test** to make sure the message arrives.

To let a whole group receive alerts, add the bot to the group. Many providers in Vietnam block Telegram; if the machine running the program cannot reach Telegram, it cannot send alerts there either.

### Connecting Zalo

Zalo is a chat app used mostly in Vietnam. The steps are the same as for Telegram, but you create the bot by finding *Zalo Bot Manager* in Zalo and choosing **Tạo bot** (create bot). The name of the bot must start with *Bot*. Zalo sends the token in a message.

Zalo limits how many messages a bot can send each month. When the limit is reached, the **Alerts** page says so.

## When a route change is reported

- The new address has to stay the same for 3 rounds in a row. Hops that have never answered 10 full rounds with exactly one address, such as just after adding a target, need 10 rounds. The recorded time is still when the new route began.
- A silent hop does not count as a route change.
- A hop whose address alternates because the provider balances load is only marked `+1`, `+2` next to the address. This is more common on Windows, which does not allow keeping all packets on one branch.
- When the program is reopened, the route is compared with the last run, so a change that happened while it was closed is still found.

## Good to know

- The version with a window only measures, records and alerts while the window is open. Minimised or covered is fine.
- With many targets, every round goes through the same first routers, and routers usually limit how many pings they answer. The first hops may therefore show grey packet loss. Increase **Every** to reduce it.
- Measuring IPv6 needs IPv6 from your provider and router. Without it, the target says that this machine has no IPv6 route, and IPv4 targets are not affected.
- On Windows, IPv6 measuring has never been tried, because Wine lacks the function for sending IPv6 pings.
- Version 0.5.0 changed how the history is stored. Once opened with this version, older versions can no longer read the history.
- `hopre-cli` 0.8.0 was installed and tried in virtual machines with Debian 12, Ubuntu 16.04, CentOS 7, Rocky Linux 9, Fedora 45, openSUSE Leap 15.6, Arch and Alpine 3.22. The ARM version was only tried on emulated Alpine, not on a real ARM machine.
- The Windows version has only been tried with Wine on Ubuntu, not on a real Windows machine.
- Data stays on the machine that runs the program: `~/.local/share/hopre` on Ubuntu, `%LOCALAPPDATA%\hopre` on Windows. Detailed measurements are kept for 7 days, about 30 MB per target when measuring every 2.5 seconds, and about twice that for IPv6. The per-minute summary is kept for 13 months, about 6 MB per target per month. Route changes are kept until the target is removed.
- The alert log is kept for 13 months; the **Alerts** page shows the latest 500 events.
- Bot tokens are in the file `noi-nhan.json` in that folder, as plain text. On Ubuntu only the owner can read this file. Anyone with a token can send messages as your bot, so do not share this file. The history file does not hold bot tokens.

## Using it responsibly

Only monitor your own machines, machines you are allowed to monitor, or public services at a moderate rate. You are responsible for what you measure.

## Development

Comments in the source code are in Vietnamese.

```bash
cargo test                # everything, about 20 seconds after building
cargo test --no-default-features --features cli --lib --test cli    # only hopre-cli
cargo test --test lab     # route changes, dead routers, pulled cables and broken ports, with real packets in a virtual network
PICTURES=/tmp cargo test --test ui english_pictures -- --ignored    # pictures of every page in English
```

To run the Windows tests on Ubuntu, install Wine:

```bash
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine cargo test --lib --target x86_64-pc-windows-gnu
```

| Folder | Contents |
|---|---|
| `src/lang.rs` | The two languages. Each sentence is written in both, side by side, where it is used |
| `src/net` | Sending and receiving packets, scheduling rounds, checking ports, finding host names. Parts for one operating system are in `socket/` |
| `src/route` | Finding route changes, lining up two routes to compare |
| `src/alert` | Alert rules |
| `src/send` | Writing and grouping messages, sending to the screen, Zalo and Telegram |
| `src/monitor.rs`, `src/monitor` | Runs measuring and alerts for all targets, writes to disk |
| `src/history.rs`, `src/store.rs` | Reading the history, SQLite storage |
| `src/report.rs`, `src/stats.rs` | Numbers for the graphs and exported images |
| `src/report` | Writing HTML and CSV files |
| `src/main.rs`, `src/home.rs` | Opening the window, where data is kept, preventing a second copy |
| `src/health.rs` | Deciding between good, watch and poor, for both versions |
| `src/ui` | The window |
| `src/cli`, `src/bin/hopre-cli.rs` | The command line version: service, commands, text tables |
| `build.rs`, `scripts` | Icon of the `.exe`, building for Windows and the command line, installing into the Ubuntu menu or as a service |

## Author

[lploi91](https://github.com/lploi91)

## Licence

The source code is under the [MIT licence](LICENSE). Licences of the libraries are in [THIRD-PARTY.txt](THIRD-PARTY.txt), and the Asap font is under the [SIL Open Font License](assets/fonts/OFL.txt). After changing libraries, run `scripts/licenses.py` again.

HopRe is an independent project and is not related to PingPlotter by Pingman Tools.
