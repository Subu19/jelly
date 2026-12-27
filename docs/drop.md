# Drop: send things to what is near

**Status: proposed. The owner has decided that it is part of Jelly, on by default and always ready. No code until the plan is approved.**

Send a photo from your phone, and the island asks. Drag a file to the island, and your phone is there to drop it on. Drop is Jelly's own, and it speaks LocalSend's language: phones and other computers keep the LocalSend app they have.

## What we build on

LocalSend's own engine: the Rust library `packages/core` in [its repository](https://github.com/localsend/localsend), which its phone and desktop apps use too. Apache 2.0; its notice goes into `NOTICE`.

- **We take**: finding devices, encryption, sending, receiving, checksums, cleaning file names. Features `discovery` and `http` only: no WebRTC, no outside server. **Nothing leaves the local network.**
- **We write**: when it runs, who may send, where things land, and everything you see.
- **Pinned to a release**, `v1.19.1` to begin with. It is not published as a library and promises no stable interface, so only one small file of ours touches it, and an update is a pull request with a test against a real phone.
- **Versions**: it speaks protocol 2.2 and still answers 1.17 and older. A version 3 is begun in the code, but its receiving side is still version 2. If LocalSend drops version 2 one day, we update the engine.
- **The name** is Drop, "works with LocalSend". Not their name, not their icon.

## The shape

```
 phone  ⇄  jelly-dropd  ⇄  D-Bus org.jelly.Drop  ⇄  island, Files, Settings, the Drop window
           no window, always there
```

| | What | Why |
|---|---|---|
| `jelly-dropd` | a small program with no window: the engine, who is trusted, what is under way | it reads what strangers send. It must not be inside the bar, and a new shell must not cut off a transfer |
| D-Bus `org.jelly.Drop` | devices, send, accept, decline, cancel, progress as signals | how every part of Jelly reaches it. Nothing asks twice: changes are told |
| `jelly-drop` | the window: devices, what was sent and received | opens when wanted, like any app, on `jelly-ui` |

It lives in `drop/`, a Cargo workspace of its own: the engine brings tokio, hyper and rustls, and neither the compositor nor the shell should build or carry those.

## Always ready

Drop is **the one thing in Jelly that runs unseen on purpose**: a phone cannot find what is asleep. This is an exception to law 1, by the owner's word. It earns it by costing next to nothing:

- It starts with the session (`jelly-dropd.service`, wanted by `jelly-session.target`) and ends with it. Not in other desktops, not before you log in.
- **It sleeps on its sockets.** It answers when another device looks. It never searches by itself: it looks for devices only while something shows them (the window, *Send to…*, a drag over the island), and stops when that closes.
- No timers while idle. The budget is under **1 wake a second** and **30 MB**, measured in step 0. If the engine cannot do that, we fix it there or say so.
- It restarts if it crashes, at most a few times, and is held to a memory limit. A laptop that sleeps cannot receive.

**Settings › Drop**, four rows:

| | Choices | At first |
|---|---|---|
| Receive from | **Everyone, and ask** · Only devices I trust · Off | Everyone, and ask |
| This computer's name | what others see | `Jelly`, with the model. Never your user name |
| Save to | a folder | Downloads |
| Trusted devices | each with a way out | none |

Off means **off**: the program ends, the port closes. Sending then starts it for as long as the sending takes.

## Receiving

1. **The island asks**: the device, what and how much: *iPhone wants to send 3 photos, 12 MB*. **Decline** and **Accept**; a menu has *Always accept from this device*.
2. **A ring** fills beside the clock. Opened: the name, how fast, Cancel.
3. **Done**: a ripple and a small picture. *Open*, *Show in Files*, or drag it out: it is on the shelf.

A text or a link shows itself with *Copy*, and *Open* for a link. Nothing is opened by itself, ever.

Do not disturb: it waits in the notices. Locked: the ask waits, and says no more than *Something wants to be received*; a trusted device's files still arrive. No answer within a minute: declined.

## Sending

- **Drag to the island**: beside *Hold*, the devices nearby. Drop it on one.
- **Files**: *Send to…* in the menu, for one or many, folders too.
- **A screenshot**: *Send* beside *Copy*.
- **The window**: drop files on a device, or paste text.

A device is a round tile: its kind, its name, a ring while it sends. The ones you use come first. None found: *Open LocalSend on the other device, on the same Wi-Fi.*

## Safe by default

It listens to a whole network, so this is not optional:

- **Always asks**, unless you trusted the device. Trust is tied to its certificate, not to its name, which anyone can take. A device that cannot prove itself is asked about each time.
- **On a Wi-Fi without a password**, Drop goes by *Only devices I trust* by itself.
- **No pictures before you accept**: only the kind, the count and the size. Names are shown cut and cleaned.
- **File names are cleaned**, nothing lands outside the folder, nothing is written over: `photo (2).jpg`. A half-received file is `.part` until its checksum fits, and is taken away if it fails.
- **Limits**: room on the disk is checked first; never more bytes than were announced; one question at a time, and one device cannot ask again and again. *Decline* offers *Not again today*.
- **Received files are never made executable.**
- The unit has no more rights than it needs (`NoNewPrivileges`, a read-only system).

**The firewall.** Port 53317 has to be open, TCP and UDP. Where `ufw` or `firewalld` is active, the installer opens it **for the local network only**, says so, and `install.sh remove` closes it again. *(Decision 1.)*

**LocalSend itself** uses the same port, so only one can run. If it is there first, Drop says so once, with *Close LocalSend*, and tries again when you next use Drop.

## One family

Drop has no look of its own: `jelly-ui`'s parts, the icon library, the theme's colours. It needs Phosphor's `device-mobile`, `laptop` and `paper-plane-tilt`, added to the shared set. In the island it is an activity like any other ([island.md](island.md)): the same ring as copying files, the same card, the same buttons.

## The steps

| | Step | Needs | Done when |
|---|---|---|---|
| 0 | **Prove it with a real phone.** A throwaway program on the engine | the owner's phone, LocalSend closed on the laptop | see below |
| 1 | **`jelly-dropd` receives**: the engine behind one file, the D-Bus name, the rules for names, room and limits | 0 | tests with the engine's own sender on the same machine: good, declined, cut off, a hostile name, too big |
| 2 | **It asks**: a notice with Accept and Decline, progress, trust; Settings › Drop | 1 | a photo comes from a phone with Jelly's own notices, no new surface |
| 3 | **It sends**: *Send to…* in Files, with the devices nearby | 1 | one, many, a folder, cancelled half way |
| 4 | **On by default**: the unit, the firewall, install, update, remove | 2 | a fresh install receives; idle cost measured |
| 5 | **The window** | `jelly-ui` step 4 | on `jelly-ui` alone |
| 6 | **The island**: asks, ring, devices under a drag, the shelf | [island.md](island.md) steps 5 and 6 | the notice of step 2 is no longer needed for it |

Steps 0 to 4 do not touch the island or the parts, so they can go on beside the other two plans. They share `main.rs`, `pages.rs` and Files' menu with others: one owner at a time.

### Start here: step 0

A throwaway on a branch that is **not merged**. The answers go into this page.

1. A program with `localsend = { git = "https://github.com/localsend/localsend", tag = "v1.19.1", default-features = false, features = ["discovery"] }`. It receives into a temporary folder and sends a file it is given.
2. With the owner's phone, both ways: a photo, a text, twenty photos at once, one file over 2 GB. The checksums fit.
3. Decline one. Cancel one half way, from each side. Turn the Wi-Fi off in the middle.
4. **How long does the phone wait for an answer?** That decides whether a minute is right.
5. Idle for a minute with a phone nearby: wakes a second, memory. And how long the engine takes to build, and how big the program is.

If the phone does not find it, look at the firewall first, then whether the Wi-Fi lets devices see each other. If the engine cannot be used as it is, stop and ask the owner. Then the choice is between writing the protocol ourselves, which is small and documented, and driving LocalSend's own command-line program.

## Cost ledger

| What runs | What the user sees for it | Starts | Stops | Idle |
|---|---|---|---|---|
| `jelly-dropd` | the phone finds this computer | log in, unless Off | log out, or Off | asleep on its sockets: under 1 wake a second, 30 MB |
| Looking for devices | the devices in a list | a list of them shows | it closes | none |
| A transfer | the ring | accepted | done or cancelled | none |
| Progress | the ring moving | a transfer runs and is seen | covered, locked, screens off: then only the end is told | none |

## States

- **No network**: *Connect to Wi-Fi to send*. It comes back by itself: NetworkManager tells.
- **Wi-Fi changes or the laptop wakes**: it listens on the new network without a restart.
- **The disk is full, the folder is gone**: said before accepting, with *Choose a folder*.
- **The other side goes away**: what arrived whole stays; the rest is taken off; *Try again*.
- **The shell restarts**: the transfer goes on, and the ring comes back.
- **Two sending at once**: the second one's question waits for the first.

## Risks

- **The engine changes under us.** Pinned, behind one file, tested with a phone. The protocol is open, so there is always another way.
- **A program that listens is a way in.** That is why it is a process of its own, asks, and has few rights. It gets a security review before step 4.
- **Longer updates**: the engine takes time to build on every Jelly laptop, though only when `drop/` changes. Measured in step 0.

## Not in this

Sending over the internet, a shared clipboard, phone notifications, a remote control, a web page for devices without LocalSend. The engine can do the last one, but only unencrypted.

## Decisions for the owner

1. **May the installer open the port for the local network?** Proposed: yes. Without it, "on by default" does nothing on a computer with a firewall, such as yours.
2. **A device you trust**: do its files come in without asking (proposed), or with a quick question each time?
