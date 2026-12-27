# Drop: send things to what is near

**Status: approved by the owner on 2026-12-27. All steps are built. Open: three weaknesses in the engine, see [What the review found](#what-the-review-found), and a try with a real phone from step 5 on.** Tick a step in the table below in the pull request that finishes it.

Send a photo from your phone, and the island asks. Drag a file to the island, and your phone is there to drop it on. There is no app to open: your devices are simply there, wherever Jelly handles a file. Drop is Jelly's own, and it speaks LocalSend's language: phones and other computers keep the LocalSend app they have.

## What we build on

LocalSend's own engine: the Rust library `packages/core` in [its repository](https://github.com/localsend/localsend), which its phone and desktop apps use too. Apache 2.0; its notice goes into `NOTICE`.

- **We take**: finding devices, encryption, sending, receiving, checksums, cleaning file names. Features `discovery` and `http` only: no WebRTC, no outside server. **Nothing leaves the local network.**
- **We write**: when it runs, who may send, where things land, and everything you see.
- **A copy of a release**, `v1.19.1` to begin with, in `drop/engine`. Taken by Cargo from its repository, it would bring all of Flutter along, on every computer that updates Jelly. It promises no stable interface, so only one small file of ours touches it, and an update is a pull request with a test against a real phone.
- **Versions**: it speaks protocol 2.2 and still answers 1.17 and older. A version 3 is begun in the code, but its receiving side is still version 2. If LocalSend drops version 2 one day, we update the engine.
- **The name** is Drop, "works with LocalSend". Not their name, not their icon.

## The shape

```
 phone  ⇄  jelly-dropd  ⇄  D-Bus org.jelly.Drop  ⇄  island, Files, dialogs, launcher, Settings
           no window, always there
```

| | What | Why |
|---|---|---|
| `jelly-dropd` | a small program with no window: the engine, who is trusted, what is under way | it reads what strangers send. It must not be inside the bar, and a new shell must not cut off a transfer |
| D-Bus `org.jelly.Drop` | devices, send, accept, decline, cancel, progress as signals | how every part of Jelly reaches it. Nothing asks twice: changes are told |
| The Nearby panel | devices, what is under way, the last things received; paste a text to send it | a panel like Wi-Fi's, in the shell that is already there. **No window and no app of its own**: a file manager for received files exists, it is Files |

It lives in `drop/`, a Cargo workspace of its own: the engine brings tokio, hyper and rustls, and neither the compositor nor the shell should build or carry those.

## Always ready

Drop is **the one thing in Jelly that runs unseen on purpose**: a phone cannot find what is asleep. This is an exception to law 1, by the owner's word. It earns it by costing next to nothing:

- It starts with the session (`jelly-dropd.service`, wanted by `jelly-session.target`) and ends with it. Not in other desktops, not before you log in.
- **It sleeps on its sockets.** It answers when another device looks. It never searches by itself: it looks for devices only while something shows them (the Nearby panel, *Send to…*, Files' sidebar, a drag over the island), and stops when that closes.
- No timers while idle. The budget is under **1 wake a second** and **30 MB**, and it keeps it: measured idle on the owner's laptop at **0 wakes a second in 15 s, and 14 MB**. With an iPhone and a Mac near: 1 wake in 15 s, 12 MB.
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
- **The Nearby panel**: paste a text or a link and pick a device.

A device is a round tile: its kind, its name, a ring while it sends. The ones you use come first. None found: *Open LocalSend on the other device, on the same Wi-Fi.*

## What only a desktop can do

LocalSend is an app, so everything goes through its window. Jelly owns the dialogs, the clipboard, the launcher and the hotspot, so a device can be part of them. In order of worth:

1. **"From a device" in every Open dialog.** A website wants a photo that is on your phone. Its Open dialog is already Jelly Files, so it has *From a device*: send the photo from the phone, and it **is** the answer. No Downloads, no looking for it. This works in every app that asks through the portal, Firefox and Chromium among them.
2. **Devices are places.** Files' sidebar has *Nearby*. Drop files on the phone as on a folder. It only takes things: a phone's own files cannot be looked through.
3. **Send it when it is back.** The phone is not there: *Send when it is near*. It costs nothing, because a phone says hello when LocalSend opens on it, and Drop is listening anyway. The files wait on the shelf, and the island says when they have gone. Only for trusted devices.
4. **Put it where it belongs.** Drag the question itself from the island onto a folder in Files: that accepts, and saves there. A trusted device can have a folder of its own: *photos from my phone go to Pictures*.
5. **Copy here, paste there.** A text or link you just copied is offered first in the Nearby panel: one click and it is on the phone. What comes back has *Copy*. Never by itself: a clipboard holds passwords.
6. **No Wi-Fi? Make one.** On a train, or where the Wi-Fi keeps devices apart, *Connect directly* turns on Jelly's hotspot and shows a QR code that the phone joins with its camera. The hotspot goes off again when the sending is done, if Drop turned it on.
7. **From the launcher**: `send report.pdf`, then the device.
8. **Undo.** *Undo* on what just came moves it to the trash.

**What stays with the phone.** Its side is LocalSend's app, which we cannot change. To receive, it most likely has to be open there, above all on an iPhone; step 0 finds out. The protocol cannot go on with a file that broke off: it starts again.

## Safe by default

It listens to a whole network, so this is not optional:

- **Always asks**, unless you trusted the device. Trust is tied to its certificate, not to its name, which anyone can take. A device that cannot prove itself is asked about each time.
- **On a Wi-Fi without a password**, Drop goes by *Only devices I trust* by itself.
- **No pictures before you accept**: only the kind, the count and the size. Names are shown cut and cleaned.
- **File names are cleaned**, nothing lands outside the folder, nothing is written over: `photo (2).jpg`. A half-received file is `.part` until its checksum fits, and is taken away if it fails.
- **Limits**: room on the disk is checked first; never more bytes than were announced; one question at a time, and one device cannot ask again and again. *Decline* offers *Not again today*.
- **Received files are never made executable.**
- The unit has no more rights than it needs (`NoNewPrivileges`, a read-only system).

**The firewall.** Port 53317 has to be open, TCP and UDP. Where `ufw` or `firewalld` is active, the installer opens it **for the local network only**, says so, and `install.sh remove` closes it again.

**LocalSend itself** uses the same port, so only one can run. If it is there first, Drop says so once, with *Close LocalSend*, and tries again when you next use Drop.

## One family

Drop has no look of its own: `jelly-ui`'s parts, the icon library, the theme's colours. It needs Phosphor's `device-mobile`, `laptop` and `paper-plane-tilt`, added to the shared set. In the island it is an activity like any other ([island.md](island.md)): the same ring as copying files, the same card, the same buttons.

## The steps

| | Step | Needs | Done when |
|---|---|---|---|
| 0 ✓ | **Prove it with a real phone.** A throwaway program on the engine | the owner's phone, LocalSend closed on the laptop | see below |
| 1 ✓ | **`jelly-dropd` receives**: the engine behind one file, the D-Bus name, the rules for names, room and limits | 0 | tests with the engine's own sender on the same machine: good, declined, cut off, a hostile name, too big |
| 2 ✓ | **It asks**: a notice with Accept and Decline, progress, trust; Settings › Drop | 1 | a photo comes from a phone with Jelly's own notices, no new surface |
| 3 ✓ | **It sends**: *Send to…* in Files, with the devices nearby | 1 | one, many, a folder, cancelled half way |
| 4 ✓ | **On by default**: the unit, the firewall, install, update, remove | 2 | a fresh install receives; idle cost measured |
| 5 ✓ | **The Nearby panel**, and *Nearby* in Files' sidebar | 3; `jelly-ui`'s parts if they are there by then | devices come and go while it is open, and nothing searches once it is closed |
| 6 ✓ | **The island**: asks, ring, devices under a drag, the shelf | [island.md](island.md) steps 5 and 6 | the notice of step 2 is no longer needed for it |
| 7 ✓ | **From a device** in Open dialogs | 2 | a photo from the phone goes into a web form in Firefox; cancelled, and too late, are handled |
| 8 ✓ | **Send when it is near**, a folder for each device, *Undo* | 3, 6 | a file sent while the phone is away arrives when LocalSend opens there |
| 9 ✓ | **Connect directly**: the hotspot and its QR code | 3 | two devices with no Wi-Fi around |

Step 7 needs no island and is the best idea here, so it may go before 5 and 6. The launcher's `send` comes with step 3, dragging the question onto a folder with step 6.

Steps 0 to 4 do not touch the island or the parts, so they can go on beside the other two plans. They share `main.rs`, `pages.rs` and Files' menu with others: one owner at a time.

### What the phone showed, 2026-12-27

An iPhone with LocalSend, `jelly-dropd` on the owner's laptop:

- A photo each way, 24 photos at once, a text and a 490 MB video arrived. A 3.5 GB video stopped half way on the phone left nothing behind.
- **It can receive only while LocalSend is open there.** Just closed, it still took a photo; seconds later it could not be reached. So *Send when it is near* means: when LocalSend is next opened on it.
- The video took five minutes. A plain copy over the same Wi-Fi was slower still, so it is the network, most likely.

**Not tried**: whether the laptop hears LocalSend being opened again (step 8 needs it, try it first there), a whole file over 2 GB, no answer until the phone gives up, declining, the Wi-Fi going away half way, an Android phone.

### Start here: step 0

*Done, with the real program instead of a throwaway. Kept for the next phone.*

A throwaway on a branch that is **not merged**. The answers go into this page.

1. A program with `localsend = { git = "https://github.com/localsend/localsend", tag = "v1.19.1", default-features = false, features = ["discovery"] }`. It receives into a temporary folder and sends a file it is given.
2. With the owner's phone, both ways: a photo, a text, twenty photos at once, one file over 2 GB. The checksums fit.
3. Decline one. Cancel one half way, from each side. Turn the Wi-Fi off in the middle.
4. **How long does the phone wait for an answer?** That decides whether a minute is right.
5. Lock the phone, then put LocalSend in the background: can it still receive? Does the laptop hear it when it opens again? *Send when it is near* depends on this.
6. Idle for a minute with a phone nearby: wakes a second, memory. And how long the engine takes to build, and how big the program is.

If the phone does not find it, look at the firewall first, then whether the Wi-Fi lets devices see each other. If the engine cannot be used as it is, stop and ask the owner. Then the choice is between writing the protocol ourselves, which is small and documented, and driving LocalSend's own command-line program.

### Built differently from the plan

- **From a device**: what comes also stays in the usual folder. The app gets that file, not a copy that nobody could find again.
- *Send when it is near* is forgotten when the session ends, and works for trusted devices only: another could take a name and wait.
- **Locked**: the lock screen shows nothing. The question waits a minute, then it is declined.
- *Decline* offers *Not again today* only from the second question on.
- The hotspot turns itself off two minutes after the last transfer, or ten if nothing was sent.

**Not tried**: steps 5 to 9 with a real phone, the hotspot and its code on a real card, *From a device* in Firefox, two monitors. The tests use two real `jelly-dropd` on one computer.

### What the review found

A security review, on 2026-12-27, of all that strangers can reach. What was in our own code is fixed: only a device that proved its certificate is shown or sent to, nagging is counted by certificate, by address and in all, a borrowed name is said, IPv6 from outside the network is refused, and a Wi-Fi nothing is known of counts as open.

**Three are in the engine, and open.** Anyone on the same network could use them to fill memory or keep Drop from answering; none gives them a file or writes one:

1. Announcements are kept without a limit, and each is answered at once by a request of its own.
2. What a device says it wants to send may be 64 MB long, and is read before anyone is asked.
3. A connection that says nothing is never closed.

They need a small change to `drop/engine`, which is a copy we do not edit, so that is the owner's to decide. On 2026-12-27 the owner chose to turn Drop on without it for now. **Still to do.**

## Cost ledger

| What runs | What the user sees for it | Starts | Stops | Idle |
|---|---|---|---|---|
| `jelly-dropd` | the phone finds this computer | log in, unless Off | log out, or Off | asleep on its sockets: under 1 wake a second, 30 MB |
| Looking for devices | the devices in a list | a list of them shows | it closes | none |
| A transfer | the ring | accepted | done or cancelled | none |
| Progress | the ring moving | a transfer runs | it ends. Covered or locked, nothing is drawn, but the shell still hears of it twice a second | none |
| The hotspot | the QR code | *Connect directly* | 2 minutes after the last transfer, 10 without one; also after the shell restarted | none |

## States

- **No network**: *Connect to Wi-Fi to send*. It comes back by itself: NetworkManager tells.
- **Wi-Fi changes or the laptop wakes**: it listens on the new network without a restart.
- **The disk is full, the folder is gone**: said before accepting, with *Choose a folder*.
- **The other side goes away**: what arrived whole stays; the rest is taken off; *Try again*.
- **The shell restarts**: the transfer goes on, and the ring comes back.
- **An Open dialog waits for a device**: only what comes while it is open, after you accept it, and of a kind the app takes. The rest goes to Downloads as always. Closed: nothing is given to the app.
- **Two sending at once**: the second one's question waits for the first.

## Risks

- **The engine changes under us.** Pinned, behind one file, tested with a phone. The protocol is open, so there is always another way.
- **A program that listens is a way in.** That is why it is a process of its own, asks, and has few rights. It gets a security review before step 4.
- **Longer updates**: the engine takes time to build on every Jelly laptop, though only when `drop/` changes. From nothing about a minute and a half on the owner's laptop; the program is 14 MB.

## Not in this

Sending over the internet, a clipboard that shares itself, phone notifications, a remote control, a web page for devices without LocalSend. The engine can do the last one, but only unencrypted.

## Decided by the owner, 2026-12-27

1. Drop is part of Jelly, on by default and always loaded; it can be turned off.
2. The installer may open port 53317, for the local network only.
3. No app and no window: the Nearby panel, Files and the island.
4. Files from a trusted device come in without asking. Everyone else is asked about each time.
