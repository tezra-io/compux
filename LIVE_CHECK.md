# Live check — browser capture (owner runs this)

> Predates protocol 13: the versions below are the ones it ran against, and a
> protocol 13 helper answers 13.

Everything in this branch is proved by unit tests: the private-state classifier per
browser family, the URL reduction to scheme + host + path, "a retitle is not a
navigation", the four browser `field.value` postures (including the unreadable read that
withholds one value without claiming a standing gap), the bounded web-area walk, and the
once-per-app `private_unknown` gap. What no automated test here can prove is what the
**Accessibility API** hands back from a real browser: this session cannot hold the
Accessibility grant, cannot open an incognito window, and no fixture can tell us what
Safari puts in a private window's title. So the live half is below, in the order that
fails fastest.

Expected outcome in one line: `browser.navigated` rows exist for Chrome and Safari with
a query-free `url`, typed text in a normal Chrome window arrives **with** its `host`,
the same text typed in an **incognito** Chrome window arrives withheld with
`private_state = 'private'` and no navigation row at all, and Safari reports
`private_state = 'unknown'` with exactly one `private_unknown` gap naming it.

## 0. Preconditions

* **`dev_local` must be configured.** The sidecar is resolved from
  `[fermix_core.plugins] dev_local` at `<dev_local>/computer_use_sidecar/bin/macos-aarch64/compux`
  (underscores). If `dev_local` is unset, the daemon downloads the pinned release sidecar
  instead and this check silently tests the OLD binary. `COMPUX_BUILD` does not affect it.
* **Safari and Chrome must be in the computer-history app allowlist.** A non-allowlisted
  app is never attached, so it can produce nothing — and consent for browser URLs IS the
  browser's allowlist entry (there is no site allowlist any more). Check `/history
  status`, or `[fermix_core.computer_history]` in `~/.fermix-dev/config.toml`. Keep one
  non-browser app (Notes) in the list too, for step 4.
* `COMPUX_DISCLAIMED=1` tells the sidecar to skip its TCC self-disclaim re-exec, so it
  runs under the **launching process's** Accessibility grant — the terminal you start the
  daemon from. If that terminal has no Accessibility grant, `observe_start` acks
  `ok:false`, capture never starts, and every query below is empty for a reason that has
  nothing to do with this change. Step 3 is what catches that before you browse.
* This is a bare local build (unsigned): macOS may ask for Accessibility again for it.

## 1. Stop the daemon, then install the built sidecar

Stop the dev daemon FIRST — replacing the binary under a running daemon leaves it talking
to the old image, and a copy-in-place can be read half-written.

```sh
SIDE=/Users/sujshe/projects/fermix-plugins/.dev-local/computer_use_sidecar/bin/macos-aarch64
BUILT=/Users/sujshe/projects/compux/native/compux/target/release/compux

# Keep the FIRST known-good binary, and never overwrite that backup on a re-run.
[ -e "$SIDE/compux.bak" ] || cp -p "$SIDE/compux" "$SIDE/compux.bak"

# Atomic replace: copy beside the target, then rename over it.
cp "$BUILT" "$SIDE/compux.new" && mv -f "$SIDE/compux.new" "$SIDE/compux"

# The installed binary must be exactly the one that passed the gates: the two
# lines must print the SAME hash as each other.
shasum -a 256 "$BUILT" "$SIDE/compux"
```

Sanity-check the wire without starting a session (the binary reads stdin, so it must be
given a line — never run it with no input, it will simply wait):

```sh
printf '{"type":"request","request_id":"r1","action":"hello","protocol_version":11,"deadline_ms":10000}\n' \
  | COMPUX_DISCLAIMED=1 "$SIDE/compux"
```

It must report `"protocol_version":11`. **Every line into this sidecar is a tagged frame
now** — a request carries a `type` and a `request_id`, and an untagged protocol-6 line
is refused rather than served. That is why the `printf` above looks nothing like the one
this document carried when it was written against protocol 6.

## 2. Start the dev daemon and watch its console

```sh
cd /Users/sujshe/projects/fermix && COMPUX_DISCLAIMED=1 mix fermix.dev
```

The sidecar's diagnostics go to **stderr**, so they appear in this console (stdout is the
NDJSON frame wire and carries no logs). One line per attach names what happened, and one
new line names a browser whose privacy posture cannot be read:

```
compux: capture: com.google.Chrome: accessibility tree enabled via AXManualAccessibility
compux: capture: com.apple.Safari: AXManualAccessibility unsupported, AXFocusedUIElement Ok — Enabled
compux: capture: com.apple.Safari: private-browsing state unreadable — typed text is withheld for it
compux: capture: <bundle>: title-only coverage — no editable content is observable
compux: capture: <bundle>: ax_refused:AXValueChanged after 3 attempts — no content is observable
```

The Safari line is expected and appears **once per session**, the first time something is
typed in Safari: no window-title marker is pinned for it (§2.2 of the v1.1 design), so its
URLs flow and its typed text does not. A `AXUIElementSetMessagingTimeout refused` line
would be new and worth reporting — the read bound is what keeps a wedged app from
stalling the observer.

## 3. Confirm capture is actually running BEFORE browsing

Ask the assistant `/history status` (the same surface that reports the coverage gaps).

It must say capture is running and list the allowlisted apps. If it says capture is
stopped or refused, fix that first — everything below would be empty and would look like
a browser bug instead of a session that never started.

## 4. The native rail still works (30 seconds, fails fastest)

This change rewired how the focused window is read, so prove the non-browser path before
trusting the browser one. Bring **Notes** to the front, click into a note, type a
sentence, click OUT of the field, wait ~3 s:

```sh
DB=~/.fermix-dev/memory.db
sqlite3 -readonly "$DB" "select type, window_title, char_len, content_withheld, text \
  from computer_history_events where bundle_id='com.apple.Notes' \
  and ts > strftime('%s','now')*1000-600000 order by ts desc limit 20"
```

There must be a `field.value` row carrying your sentence and a `window.focused` /
`window.title_changed` row carrying the note's title. An empty `window_title` on every row
means the focused-window read regressed — stop and report that, the browser steps all
depend on it.

## 5. Browsers

Before reading any of these as a browser bug: a URL is only ever read for a browser whose
**accessibility tree is on**, so the step-2 console line for that browser must say
`accessibility tree enabled via AXManualAccessibility` or end in `— Enabled`. A
`coverage unknown, will re-probe` or `title-only` line means there is no web area to find
and no navigation row can exist; that is the app's tree, not this change.

### 5a. Normal Chrome window — URLs and typed text

In a **normal** (non-incognito) Chrome window visit two pages that are plainly different,
at least one with a query string, e.g. `https://github.com/tezra-io/compux` and then
`https://duckduckgo.com/?q=accessibility+api`. Then click into a text box on a page (a
search field, a comment box) and type a sentence. Switch tabs once. Wait ~3 s.

```sh
DB=~/.fermix-dev/memory.db
sqlite3 -readonly "$DB" "select type, url, host, page_title, window_title, private_state, \
  content_withheld, char_len, gap_reason from computer_history_events \
  where browser_id='com.google.Chrome' and ts > strftime('%s','now')*1000-600000 \
  order by ts"
```

Read it like this:

* A `browser.navigated` row **per page**, with `private_state = 'not_private'`, a
  non-empty `host`, and a `url` that contains **no `?` and no `#`** — the DuckDuckGo row
  must read `https://duckduckgo.com/` with the query gone. A `?` in a stored URL is inv.
  27 broken and the most important thing this step can catch.
* **No second row for the same page.** A spinner retitling a loading page is not a
  navigation; two rows one page title apart, or a row per second while a page loads, is
  the debounce or the change check failing.
* The tab switch produces its own `browser.navigated` row (a different `tab_ref`), which
  is how you confirm the per-window cache does not pin the first tab's URL forever. If the
  tab switch produced **no** row while the window title clearly changed, report that: the
  cached web area is answering for the previous tab.
* The typed sentence arrives as a `field.value` row with `content_withheld = 0`, the text
  present, `private_state = 'not_private'`, and a `host` — **the host of the page it was
  typed on**, carried over from that window's last navigation. A `field.value` with text
  but an empty `host` means the correlation did not bind, which is what §13.2 exists to
  prevent; report it.
* A Chrome window whose **title could not be read** is treated as a window that might be
  incognito with its marker unseen: it sends **no `browser.navigated` row at all**, and a
  value typed in it arrives withheld. So a gap in the navigation rows is not necessarily a
  URL bug — if a page you visited has no row, check whether the neighbouring rows for that
  window have a `window_title` at all.
* **No `private_unknown` gap row for Chrome, ever.** Chrome's marker is pinned, so that
  gap is not a thing its windows can owe. A window whose title the sidecar could not read
  withholds *that one value* (it arrives `private_state = 'unknown'`, `content_withheld =
  1`) and says nothing about the app — a single failed read must never name Chrome
  private-unknown for the rest of the session. If a `private_unknown` row names Chrome,
  that split has regressed; report it.

### 5b. Incognito Chrome window — nothing leaves

Open a **new incognito window** (⇧⌘N), visit one page in it, click into a text field and
type a sentence. Wait ~3 s.

```sh
sqlite3 -readonly "$DB" "select type, url, host, private_state, content_withheld, \
  char_len, window_title from computer_history_events \
  where browser_id='com.google.Chrome' and ts > strftime('%s','now')*1000-300000 \
  order by ts"
```

* There must be **no `browser.navigated` row at all** for the incognito window, and no row
  anywhere carrying that page's URL or host. A private window's URL never crosses the Port
  (inv. 26). This is the single most important assertion in this document.
* The typed sentence must appear as a `field.value` row with `private_state = 'private'`,
  `content_withheld = 1`, a `char_len` matching what you typed, and **no** `text`, **no**
  `host`, **no** `tab_ref`.
* There must be **no** `private_unknown` gap for this: a private window is working as
  designed, not a coverage gap.
* `window_title` on nearby Chrome rows is what the classifier read. If the incognito rows
  are `not_private`, the marker did not appear in the title — copy the `window_title`
  value into the report, it is the evidence the table is wrong.

This step is what pins the whole Chromium family. Chrome, Canary, Beta, Dev and Chromium
share one code base and one `Incognito` window-title string, so verifying stable Chrome
here is what licenses all five entries in `PRIVATE_WINDOW_MARKERS`. Nothing else is
pinned.

### 5c. Safari — URLs yes, typed text no

In Safari visit two pages in a normal window, then type a sentence into a field.

```sh
sqlite3 -readonly "$DB" "select type, url, host, page_title, private_state, \
  content_withheld, char_len, gap_reason, window_title from computer_history_events \
  where bundle_id='com.apple.Safari' and ts > strftime('%s','now')*1000-600000 \
  order by ts"
```

* `browser.navigated` rows with `private_state = 'unknown'`, a real `url` (query-free) and
  `host`. Unknown gates TEXT, not URLs — consent is per browser.
* The typed sentence arrives withheld: `private_state = 'unknown'`, `content_withheld = 1`,
  a `char_len`, no `text`.
* Exactly **one** `observer.gap` row with `gap_reason = 'private_unknown'` for the whole
  session, and it names Safari in `bundle_id`. More than one row per session is the
  once-per-app ledger failing; zero rows means the session never reached a Safari value.
* If Safari produced **no** `browser.navigated` rows while Chrome did, the `AXURL` read is
  the suspect: Safari's web area may answer with a type other than `CFURL` (the read
  refuses anything else rather than reinterpreting it). Report that, with whether
  `page_title` came through on any Safari row.

## 6. Pinning another browser family

Everything except the Chromium family is deliberately **unpinned** — Safari, Brave, Arc,
Opera, Vivaldi, **and Edge and Firefox**, whose candidate markers (`InPrivate`,
`Private Browsing`) are recorded in a comment beside `PRIVATE_WINDOW_MARKERS` but have
never been checked against a live private window of those browsers. An unpinned browser
records where you go and withholds what you type, and says so once per session. Pinning a
marker that turns out to be wrong would leak typed text out of a private window, which is
why none of them is pinned on reputation.

Pinning one is a 5-minute job, per browser:

1. Open a **private** window and a **normal** window of that browser on comparable pages,
   and type a character into a field in each (a value is what makes the classifier read
   the window title).
2. Run the `window_title` query below against that browser's `bundle_id`, find the
   substring the private window's title has and the normal one does not, add
   `("<bundle_id>", "<marker>")` to `PRIVATE_WINDOW_MARKERS` in
   `native/compux/src/capture.rs`, extend
   `private_state_reads_each_pinned_family_from_its_window_title` and drop that bundle id
   from `private_state_is_unknown_without_pinned_evidence`.
3. Rebuild (`cargo build --release`), reinstall per §1, and re-run **§5b** against that
   browser: its private window must produce no navigation row and a withheld value.

Safari is the one worth doing first, and it may not be a title marker at all:

## 6a. Pinning Safari

Safari is deliberately **unpinned**: no window-title marker for it has been checked
against a live private window, and pinning a wrong one would leak typed text out of a
private window, where an unknown one only loses capture. Closing that is a 5-minute job
for the owner, and this is it.

1. Open one **normal** Safari window and one **private** Safari window on comparable
   pages, and type a character into a field in each (a value is what makes the classifier
   read the title).
2. Compare the `window_title` column of the two, which is on every row precisely so this
   comparison needs no extra tooling:

   ```sh
   sqlite3 -readonly "$DB" "select private_state, window_title, type from \
     computer_history_events where bundle_id='com.apple.Safari' \
     and ts > strftime('%s','now')*1000-600000 and window_title is not null \
     order by ts desc limit 30"
   ```

3. If the private window's title carries a distinguishing substring the normal one does
   not (e.g. `Private Browsing`), that is the marker: add
   `("com.apple.Safari", "<marker>")` to `PRIVATE_WINDOW_MARKERS` in
   `native/compux/src/capture.rs`, extend
   `private_state_reads_each_pinned_family_from_its_window_title`, and re-run this
   section — Safari then behaves like Chrome in 5a/5b.
4. If the titles are **identical**, the signal is not in the title. Inspect the private
   window with **Xcode's Accessibility Inspector** (Xcode → Open Developer Tool →
   Accessibility Inspector, target Safari, walk the toolbar) and note the attribute that
   distinguishes a private window — Safari 17+ is reported to expose a `Private Browsing`
   element there. Record the exact attribute and its value in
   `docs/design/MILESTONE_32_COMPUTER_HISTORY_V1_1.md` §2.2 of the fermix repo. Reading a
   toolbar element is a different code path from the title table, so it is its own change;
   until then Safari stays `unknown` and the gap says so, which is the documented posture.

Do the same for any browser you actually use that is not in the table (Brave, Arc, Opera,
Vivaldi, Safari Technology Preview): they are all `unknown` today for the same reason.

## 7. Restore

```sh
# stop the daemon first, then:
SIDE=/Users/sujshe/projects/fermix-plugins/.dev-local/computer_use_sidecar/bin/macos-aarch64
mv -f "$SIDE/compux.bak" "$SIDE/compux"
```

Restart the daemon afterwards. One caveat about the accessibility switch: the sidecar
turns an app's tree back off when it detaches and at process exit, but a **SIGKILLed**
sidecar runs neither path, so a Chromium app it activated keeps `AXManualAccessibility`
set until that app quits. Nothing else needs undoing, and an app whose owner already had
the switch on is never touched.

---

# Live check — held input is released on every path (M42 slice 2, R0)

> Predates protocol 13: the steps' own `hello` lines say 11. `cx.py` below is kept
> current, and every later section runs it.

The unit tests prove the shape of this: for each of `left_click`, `left_click_drag`,
`paste` and `key`, a refusal injected at **every** step of the sequence ends with
nothing recorded as held and the clipboard as the user left it, the release order is
the reverse of the press order, and a panic mid-sequence still releases. What they
cannot prove is the only thing that matters to a person sitting at the machine: that
the release actually reaches the window server, so a failed action does not leave the
Command key down or the left button dragging. This session holds no Accessibility
grant and can post no input at all, so the live half is below, in the order that
fails fastest.

Expected outcome in one line: every action still behaves exactly as it did, and when
one of them fails part way through, the desktop is left the way it was found — no
modifier down, no button held, and the clipboard still holding the owner's own text.

## 0. Preconditions

* **Build the sidecar from this branch**: `cd native/compux && cargo build --release`.
  The binary is `native/compux/target/release/compux` — call it `$CX` below. No
  daemon, no Fermix and no model is needed for any step here.
* **Every step drives the sidecar through the small script below, not through a bare
  `printf`.** An action request must carry the boot identity the sidecar minted at
  start-up, and the only way to learn it is to say `hello` first on the same process.
  Since protocol 8 an action that addresses a point must also name the IMAGE that
  point was read in, and since protocol 9 an action addressed at a CONTROL must name
  the `elements` reply that listed it. Only a screenshot or an `elements` can mint
  one. A single `printf` can do none of that, so `cx.py` says hello, takes whichever
  of the two an action needs before sending it, then sends each action you give it
  as a tagged frame and prints the reply.
* **One sidecar, many actions.** The observation table is PER PROCESS, so an id
  from an earlier run of the script can never resolve in a later one — it answers
  `unknown_observation`, which is a different fact from the `stale_element` some
  steps below are checking for. So `cx.py` also reads actions from stdin, one JSON
  object per line, and keeps the same sidecar for all of them. Any step that spans
  more than one action (listing then pressing, relaunching an app in between) uses
  that form, and every such step below says so.
* `COMPUX_DISCLAIMED=1` makes the sidecar skip its TCC self-disclaim re-exec, so it
  runs under the **launching terminal's** Accessibility grant. Without that variable
  it re-execs into its own (unsigned, brand-new) identity, which has no grant — which
  step 3 uses on purpose. The terminal needs **Screen Recording** too now, because
  every step that clicks takes a screenshot first to have an image to aim at.
* **macOS 27.3 moved the Accessibility grant.** A terminal already in Privacy &
  Security, Accessibility (granted before 27.3) keeps it, and nothing here changes.
  Otherwise that list takes only assistive technology: add the terminal under
  **System & App Protection Override** instead, then either choose the apps the
  steps touch, each at **At Any Time** (never **Ask First**: a prompt mid-step
  spoils the step), or pick **Bypass System Protections** for the sitting and
  remove it afterwards. macOS may show its own indicator while the terminal
  controls another app; that is expected, and it is not compux's badge. Write down
  which pane the grant came from: whether the accessibility API behaves the same
  under the Override is part of what a run shows.
* **Coordinates are pixels in the image the action names** — the screenshot the
  script takes for it, whose long edge is at most 1366, not physical pixels. Pick a
  point over empty desktop; it does not have to be precise for any step here.
* Nothing below writes to `~/.fermix*` or to any database, and nothing needs the
  `dev_local` sidecar to be replaced. Do that only if you also want to check the
  actions through the assistant.

```sh
CX=/Users/sujshe/projects/compux/native/compux/target/release/compux

cat > /tmp/cx.py <<'PYEOF'
import json, os, subprocess, sys

# The environment is passed through UNCHANGED, so `COMPUX_DISCLAIMED=1 python3 …`
# runs the sidecar under this terminal's Accessibility grant and plain `python3 …`
# makes it re-exec into its own ungranted identity. Step 3 needs the second.
side = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                        env=os.environ.copy(), text=True, bufsize=1)

seq = [1]

def send(frame):
    side.stdin.write(json.dumps(frame) + "\n")
    side.stdin.flush()

def recv():
    reply = json.loads(side.stdout.readline())
    if "data" in reply:                      # an image, abbreviated so this is readable
        reply["data"] = "<%d base64 bytes>" % len(reply["data"])
    return reply

send({"type": "request", "request_id": "r1", "action": "hello",
      "protocol_version": 13, "deadline_ms": 10000})
hello = recv()
print("hello   ", json.dumps(hello))

envelope = {"sidecar_generation": hello["sidecar_generation"],
            "session_generation": 1, "authorization_generation": 1}

def act(body):
    seq[0] += 1
    frame = {"type": "request", "request_id": "r%d" % seq[0], "deadline_ms": 30000,
             "mutation_seq": seq[0] - 1}
    frame.update(envelope)
    frame.update(body)
    send(frame)
    return recv()

# A coordinate is pixels in the image you name and a reference is a control in the
# list you name, so every addressed action needs one of the two — and only a
# screenshot or an `elements` mints one. This takes a fresh one before each such
# action rather than reusing it, so no step can fail on an observation that expired
# while you were reading.
ADDRESSED = {"left_click", "right_click", "double_click", "mouse_move",
             "left_click_drag", "scroll", "inspect", "press", "set_value"}

def run(body):
    if body.get("action") in ADDRESSED and "observation_id" not in body:
        # A control is named in an `elements` reply; a point, in a screenshot. Both
        # are taken IN THE SAME WINDOW the action names, when it names one: an image
        # of the display would put the action's coordinates in a space the bound
        # window's transform knows nothing about.
        into = {"target_id": body["target_id"]} if "target_id" in body else {}
        if "element_ref" in body:
            listed = act({"action": "elements", **into})
            print("elements", json.dumps(listed))
            body["observation_id"] = listed.get("observation_id")
        else:
            shot = act({"action": "screenshot", **into})
            print("image   ", json.dumps(shot))
            body["observation_id"] = shot.get("observation_id")
    print("action  ", json.dumps(act(body)))

for argument in sys.argv[2:]:
    run(json.loads(argument))

# Then keep reading from stdin, so a sequence of actions shares ONE sidecar — and
# therefore one observation table. Type a JSON object per line and press return;
# ctrl-D ends the session. Run it with </dev/null to skip this entirely.
if sys.stdin.isatty():
    print("ready  (one JSON action per line, ctrl-D to finish)")
for line in sys.stdin:
    line = line.strip()
    if line:
        run(json.loads(line))

side.stdin.close()
PYEOF
```

`select_target` and `release_target` are ordinary actions to this script: send one,
naming its `mode`, and every later line may carry `"target_id": "t1"`, and the
script then takes its screenshots and listings in that window rather than on the
display.

The first line it prints is always the handshake, and it must say
`"protocol_version": 13`, with a `capabilities.observations` of
`{"max": 3, "ttl_ms": 30000}`. If it does not, the binary is not the one you just
built. Every `image` or `elements` line names the reply the action after it is
aimed at. If that line reads `"ok": false`, the sidecar could not capture — the
launching terminal needs **Screen Recording** as well as Accessibility — and the
action after it is refused `observation_required` for that reason and no other.

## 1. The success paths still land (30 seconds, fails fastest)

This change rewrote the inside of four input verbs, so prove they still do what they
did before worrying about how they fail. Open TextEdit with an empty document and
bring it to the front.

```sh
# A modified click. The modifiers are now released in the REVERSE of the order they
# were pressed, which is the one ordering difference in the whole change.
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" \
  '{"action":"left_click","x":400,"y":300,"modifiers":["cmd","shift"]}'

# A drag. Pick two points over a Finder window with an icon under `from`.
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" \
  '{"action":"left_click_drag","from":{"x":400,"y":300},"to":{"x":520,"y":380}}'

# A paste, with the owner's own clipboard put back afterwards.
printf 'the owner clipboard' | pbcopy
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" \
  '{"action":"paste","text":"pasted by compux"}'
pbpaste; echo
```

The click and the drag each print an `image` line first — the screenshot their
coordinates are read in, which the script takes for them — and the paste none,
because it addresses no point. Each action line must answer `"ok": true`, and each
carries a `receipt` whose `dispatch` reads `sent` — that is the sidecar saying the
input reached the screen. The click must click where a cmd-shift-click would;
the drag must actually drag the icon (not demote to a click and leave it where it
was — that is the interpolated path and its dwell, unchanged here); `pasted by
compux` must appear in the document and `pbpaste` must print `the owner clipboard`.

Then, with your hand off the keyboard, type a letter into the document. It must type
the letter. A letter that fires a menu shortcut instead means a modifier is still
down after a **successful** action, which would be a new defect in this change, not
the one it fixes — stop and report it.

## 2. The sidecar still starts, and 75 still means one thing

The disclaim re-exec runs on every launch and now reports a failed spawn attribute as
**77** instead of 75, so that a real capture stall is the only thing that ever exits
75. A botched edit there breaks every launch, which step 1 already exercised — but
check the disclaimed path too, since step 1 skipped it:

```sh
printf '{"type":"request","request_id":"r1","action":"hello","protocol_version":11,"deadline_ms":10000}\n' \
  | "$CX"; echo "exit=$?"
```

It must print the hello frame with `"protocol_version":11` and `exit=0`. An exit in
the 70s here is a disclaim failure and the
stderr line above it names which step; report the number. There is no way to provoke
`posix_spawnattr_setflags` failing on a healthy machine, so 77 itself is proved by
the unit gate (`no_disclaim_exit_code_collides_with_the_capture_stall`) and not here.

## 3. A failed paste leaves the clipboard as it was (no patched build)

This is the one failure that can be provoked without touching a line of code, and it
is the most damaging of the three: before this change a paste that could not reach
the keyboard still overwrote the clipboard and never put it back, silently destroying
whatever the owner had copied.

Run the sidecar **without** `COMPUX_DISCLAIMED`, so it re-execs into its own unsigned
identity, which holds no Accessibility grant:

```sh
printf 'the owner clipboard' | pbcopy
python3 /tmp/cx.py "$CX" '{"action":"paste","text":"pasted by compux"}'
pbpaste; echo
```

* The action line must read `"ok": false` with `"error": "init input: ..."` and a
  `receipt` whose `dispatch` is `not_sent` — the keystroke never
  reached the desktop. A stderr line above it reads `compux: Key(Meta) was NOT
  released: init input: ...`: the guard recorded the modifier before posting it (it
  has to — a call can fail after the event is already out) and could not lift it
  through the same dead connection. It is reported there on purpose and kept OUT of
  the reply, so the action's own error names the one thing that actually went wrong.
* `pbpaste` must print **`the owner clipboard`**. This is the assertion. Before this
  change it printed `pasted by compux` and the owner's text was gone for good.
* If the action line reads `"ok": true` instead, this identity happens to already
  hold an Accessibility grant and the step proved nothing. There is a fallback, and
  it takes away a grant you use every day, so do it deliberately:

  1. System Settings → Privacy & Security → Accessibility, switch the entry for your
     **terminal** OFF. Quit and reopen the terminal so the change is observed.
  2. Re-run the two commands above **with** `COMPUX_DISCLAIMED=1` and read the same
     two assertions.
  3. **Switch that entry back ON immediately, before doing anything else**, quit and
     reopen the terminal again, and confirm it is on: the entry must show a filled
     toggle in that same list. A terminal left without its Accessibility grant
     silently breaks every later step of this document and a good deal else besides.

  Step 6 asks you to confirm this a second time at the end, because the moment to
  discover a grant is still off is not three days from now.

## 4. A failed click leaves no modifier down (throwaway build)

A click cannot be made to fail mid-sequence from the outside: everything that can
refuse, refuses before the first modifier goes down. So this one needs a deliberately
broken binary. **The patch below must never be committed** — it is a one-line
throwaway, and step 6 rebuilds over it.

In `native/compux/src/held.rs`, make the button event refuse. Insert the `if` below
as the first statement of `impl Platform for Real`'s `button`, leaving the rest of
the function as it is:

```rust
    fn button(&mut self, button: Button, direction: Direction) -> Result<(), String> {
        if direction == Direction::Click {
            return Err("provoked".to_string()); // TEMPORARY — never commit
        }
```

Only the click verbs go through `Direction::Click`, so a drag is untouched by it.
`cargo build --release`, then, with TextEdit in front and a document focused:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" \
  '{"action":"left_click","x":400,"y":300,"modifiers":["cmd","shift"]}'
```

* The action line must read `"ok": false` with `"error": "provoked"`.
* **Now type a letter into the document, with your hand off every modifier.** It must
  type the letter. If it fires a shortcut (or selects to the end of the line), Command
  or Shift is still down — that is the defect, and it is what the old code did on
  every failed click. Recover by physically tapping each of Command and Shift once.
* Run it again with `"modifiers":["cmd","shift","alt","ctrl"]` and type again. All
  four must be up.
* The `receipt` on that refusal reads `"dispatch": "partial"`: the modifiers reached
  the screen and the click did not.

## 5. A failed drag leaves no button held (same throwaway build)

Undo the step-4 patch and instead make every drag step refuse — the failure lands
between the press and the release, which is where the left button used to be
stranded. In the same file, replace the BODY of the `#[cfg(target_os = "macos")]`
`drag_step` (the one that calls `crate::pointer::drag_step`), renaming its two
parameters so the build stays quiet:

```rust
    #[cfg(target_os = "macos")]
    fn drag_step(&mut self, _x: i32, _y: i32) -> Result<(), String> {
        Err("provoked".to_string()) // TEMPORARY — never commit
    }
```

`cargo build --release` — it warns that `pointer::drag_step` and its CoreGraphics
externs are now unused, which is the patch doing its job and not a problem. Then,
over a Finder window with an icon under `from`:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" \
  '{"action":"left_click_drag","from":{"x":400,"y":300},"to":{"x":520,"y":380}}'
```

* The action line must read `"ok": false` with `"error": "provoked"` and a `receipt`
  whose `dispatch` is `partial` — the press landed and the drag did not finish.
* **Then move the pointer around with your hand, touching nothing.** Nothing may be
  dragged and no rubber-band selection may appear. If the desktop is dragging the
  icon or drawing a selection rectangle with you, the left button is still down —
  the old behaviour, and the single worst symptom in this change, because it takes a
  physical click to clear and it drops whatever it is holding wherever you stop.
* Recover, if it does stick, with one physical click.

## 6. Restore and rebuild

```sh
cd /Users/sujshe/projects/compux && git diff --stat native/compux/src/held.rs
```

That must report **no** change once you have undone the step-4 and step-5 patches.
Then `cargo build --release` once more, so no provoked binary is left on disk, and
re-run step 1 to confirm the clean build still works.

Finally, **if step 3 had you switch your terminal's Accessibility grant off, confirm
it is back on**: System Settings → Privacy & Security → Accessibility, the entry for
your terminal, filled toggle. Step 1 passing again is the practical proof — it cannot
click without it.

## 7. What this check still cannot prove

* **A SIGKILLed sidecar releases nothing.** The guard covers a returned error and a
  panic; it cannot run after `kill -9`, and the technical design says as much. If the
  daemon force-kills a sidecar mid-drag, the button stays down. That is a known limit
  of this slice, not a regression — cancellation as a control arrives with the
  protocol work.
* **A release the window server drops.** If a release event is posted and accepted
  but the target application never processes it, compux believes the key is up. The
  sidecar reports what it posted, and what it could not post it names on stderr and
  in the action's own error.
* **The three remaining sequences that hold nothing** (`mouse_move`, `scroll`,
  `type`) were not changed and hold no key or button to leak.

---

# Live check — the protocol-7 wire and Pause (M42 slice 2)

> Predates protocol 13: the versions below are the ones it ran against, and a
> protocol 13 helper answers 13.

The wire itself is proved here, and more than by unit tests: this session drove the
BUILT sidecar through the REAL `Compux.Transport` end to end — the handshake with a
boot generation (at 7 then; slice 3 has since moved it to 8, and the commands below
say 8 because that is what this tree speaks), a `pause` acknowledged in 19 ms while a 20-second `wait` was
running and naming it in `in_flight_request_id`, that wait ending `cancelled`, a
click refused `paused` with a `not_sent` receipt, a click at the revoked generation
refused `stale_generation`, `resume`, and a clean stop. So the two halves agree on
the wire, and none of the steps below is about that.

What is left is everything that needs a real desktop and a real daemon: that a
pause stops input the human can SEE stopping, that the button and the modifiers are
up afterwards, and that the computer-history rail still records after the version
moved under it. In the order that fails fastest.

## 0. Preconditions

* Install the built sidecar under `dev_local` exactly as §1 of the browser-capture
  check above describes (stop the daemon first, atomic replace, compare the
  sha256). `COMPUX_BUILD` does not affect it.
* **Fermix must be on the matching branch.** The handshake is exact-version with
  no legacy mode: a Fermix on any other protocol refuses at `hello` and computer
  history degrades with a protocol mismatch. That is the
  design working, not a fault to report.
* `CX=/Users/sujshe/projects/compux/native/compux/target/release/compux` for the
  two steps that drive the binary directly.

## 1. The handshake, before any daemon (10 seconds)

```sh
printf '{"type":"request","request_id":"r1","action":"hello","protocol_version":11,"deadline_ms":10000}\n' \
  | COMPUX_DISCLAIMED=1 "$CX"
```

One line back, `"type":"response"`, `"request_id":"r1"`, `"protocol_version":11`, a
`"sidecar_generation"` that starts `boot-`, a `"capabilities"` object listing
`["foreground_hid","ax"]`, the three controls and
`"observations":{"max":3,"ttl_ms":30000}`. A different `protocol_version` means the
installed binary is not the one you just built — fix that before anything else.

## 2. The daemon comes up and an action still lands

Start the dev daemon and ask the assistant for something that uses the computer:
a screenshot, then a click on something harmless. Both must work exactly as they
did. A `sidecar_unavailable` or a handshake refusal in the console means the
pinned Fermix and this sidecar disagree on the version — see preconditions.

## 3. `/pause` during a long drag stops it part way and releases the button

This is the step the whole slice exists for, and the one no test here can reach.

Ask the assistant to drag something across a window that takes a moment — a file
from one Finder window to another, a slider, a piece on a board — and while it is
moving, send `/pause`.

* The reply must say it is paused, and **name the action that was still running**
  (that is `in_flight_request_id` reaching the surface).
* The dragged object must stop **part way**, not snap to its destination and not
  return to its origin.
* **Then move the pointer with your hand, touching nothing.** Nothing may be
  dragged and no selection rectangle may appear. If the desktop is still dragging,
  the left button was left down — that is the failure this slice must not have, and
  it is worth reporting with whatever the assistant said.
* Ask for another click while still paused. It must be refused, and the refusal
  must say paused rather than fail as a timeout.
* `/resume`, then click again: it must work. A click that stays refused after a
  resume means the authorization generation did not move.

## 4. `/pause` during a `wait` returns at once

Ask for something that makes the assistant wait (a "wait ten seconds and then look
again" flow), and `/pause` two seconds in. The pause must be acknowledged
immediately — not after the wait finishes — and the waiting action must end
reporting that it was cancelled. A pause that only answers when the wait is over
means the control reader is not on its own thread.

## 5. Computer history still records after the version bump

The capture rail moves with the rest of the wire, so re-run §4 of the
browser-capture check above (type a sentence into Notes, then read the
`computer_history_events` rows back). There must be a `field.value` row carrying it.

If capture does not start, the console names why. Two refusals mean different
things and only one is a bug:

* `protocol_mismatch ... sidecar: 8` — a Fermix on an older protocol against this
  sidecar. Expected; fix the pairing.
* `observe_start_refused` — the sidecar accepted the frame and declined to start,
  which is the Accessibility grant, not the version.

## 6. What this check still cannot prove

* **A pause cannot retract a call already inside the window server.** The
  acknowledgement names that request rather than claiming it stopped; if the very
  last event of a drag lands after your `/pause`, that is the documented promise,
  not a defect.
* **`type` and `scroll` are not interruptible, but they no longer make the sidecar
  deaf.** Each is a single platform call with no loop of ours inside it, so it is
  checked at the gate before dispatch and not during: a pause sent mid-`type` stops
  the NEXT action, not that one. What it DOES do immediately is answer — the gate's
  mutex is released before the call begins, so the acknowledgement comes back at once
  and names the typing in `in_flight_request_id`. Worth confirming by hand: ask the
  assistant to type a long paragraph somewhere harmless and send `/pause` while it is
  going. The reply must come back straight away and name the action; the typing then
  finishes, and the next action is refused. A `/pause` that only answers once the
  typing has ended is the failure — it is what gets this sidecar killed mid-type.
* **A SIGKILLed sidecar still releases nothing** — unchanged from the held-input
  check above.

---

# Live check — observation identity and geometry (M42 slice 3)

This slice fixed a coordinate defect nobody here can see. On a display at 2x, the
old constructor read the display's width in POINTS into its PHYSICAL width and then
halved the already-logical bounds and origin: the model saw and could reach only the
top-left quarter of the screen, and every click on a second display landed on the
display next door. At 1x — the only panel this machine has — every one of those is
the identity, which is why it has never shown.

So the geometry is now built from a ratio MEASURED on the frame that was really
captured, not from the display mode, and both answers a capture API can give (the
backing scale, or 1x) map correctly. The unit tests prove both worlds and both
origins. **What only a real Retina panel and a real second display can prove is
which world this machine is in, and that a click lands where the model looked.**

The other half is addressing: every reply that hands out coordinates names its
image, and every action that sends coordinates back names one. That part was proved
in this session against the built sidecar — `observation_required` on a click with
no id, `unknown_observation` on a made-up one, `unknown_field` on a click carrying a
`region`, each with a `not_sent` receipt — so the steps below are only what needs a
screen.

Expected outcome in one line: on a Retina display, in EVERY scaled mode it offers,
the model sees the WHOLE screen and a click lands where it looked, full screen and
zoomed; the same beside a display of a different backing scale, including one placed
left of or above the main one; changing the display between a screenshot and a click
is refused rather than relocated; and an image older than thirty seconds is refused
while a fresh one works.

The refusal to watch for is `capture_geometry_mismatch`. It is deliberately
fail-closed — a wrong click is worse than a refusal — and its `detail` line carries
every number that went into the decision, so it is a complete bug report on its own.
Steps 2 and 3 are the two configurations most likely to produce one.

## 0. Preconditions

* The sidecar built from this branch, installed under `dev_local` exactly as §1 of
  the browser-capture check describes (stop the daemon first, atomic replace,
  compare the sha256), and Fermix on the matching branch — the handshake is
  exact-version.
* **A Retina display.** Any MacBook panel will do; the owner's 3840x1080 desktop
  panel is 1x, where the whole defect is the identity, so §1 and §2 prove nothing on
  it. Run those on the laptop's own screen. §4 to §7 are true on any display.
* For §3, both displays at once, and at least one arrangement with the second one
  placed to the LEFT of or ABOVE the main one, which is what gives it a negative
  origin.
* `CX=/Users/sujshe/projects/compux/native/compux/target/release/compux` and the
  `/tmp/cx.py` from the held-input check above, which now takes a screenshot before
  any action that addresses a point.

## 1. The whole screen, and a click that lands (the defect, fails fastest)

Ask the assistant for a screenshot of the Retina display and look at it.

* **It must show the whole screen.** The old code sent the top-left quarter and said
  nothing was wrong, because the click map agreed with it: the model simply lived in
  a quarter of the desktop. A screenshot that shows a quarter here means this fix
  did not take.
* No `capture_geometry_mismatch` anywhere in the reply or the console — see §2 for
  what to do if there is one.
* Then ask it to click something small and unambiguous near a CORNER of that screen
  (a menu-bar item at the top right, the Dock's last icon). It must land on that
  thing. A click that lands at half its coordinates, or a quarter of the way in, is
  the defect in the other direction and is worth reporting with the screenshot.
* Ask it to zoom into a region and click something inside the zoomed image. That
  must land too: the crop's transform is the one stored with the crop.

## 2. Every scaled mode of that display

This is the configuration most likely to trip the new rule, and the one no test here
can reach. A Retina panel is normally run SCALED — System Settings → Displays offers
"More Space" and "Larger Text" beside the default — and each of those is a different
number of points over the same physical panel. The helper measures the ratio from
the frame it actually captured, so each mode should simply measure differently.

For **each** setting Displays offers on that panel, including the default and both
extremes, take a screenshot and write down three numbers from the reply: the image's
`width`x`height`, the `physical` width and height, and `scale`. Then click something
near a corner.

* Every mode must show the whole screen and land its click.
* **If `capture_geometry_mismatch` fires, that IS the bug report.** Its `detail` line
  carries the frame's size, the display's size in points, the mode's backing scale
  and both measured ratios — copy it verbatim along with the mode you had selected.
  Computer use refusing there is the design working, not a crash: the helper found a
  frame it cannot explain and would rather refuse than click somewhere nobody chose.
  Everything else in Fermix keeps working; only computer use on that display stops.
* A mode that answers `scale` 1 on a Retina panel is not a fault either — it means
  the capture came back at 1x, which this code handles. Write it down; it is the one
  fact nobody has yet observed.

## 3. Two displays with DIFFERENT backing scales

The pairing that breaks assumptions: a 1x external monitor beside a Retina panel.
Each display is measured on its own, so neither's ratio may leak into the other.

Do it in both arrangements, because which display is "main" changes the origins:

1. Retina panel main, 1x external to the RIGHT.
2. 1x external main, Retina panel to the right — and then, once, with the second
   display placed to the LEFT of or ABOVE the main one, so its origin goes negative.

In each arrangement, for **each** display: a full screenshot (whole screen, no
mismatch) and a click near a corner. The click must land on the display it was read
from. This is the case the old code got most wrong: the origin was halved, so a
click meant for the second display landed somewhere on the first.

If `capture_geometry_mismatch` fires on one display and not the other, say which —
the `detail` names the display's size in points, which identifies it.

## 4. The image is named, and the name is what a click carries

Drive the sidecar directly, with TextEdit or Finder in front:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" '{"action":"left_click","x":400,"y":300}'
```

* The `image` line carries `"observation_id"` (four characters, a dash, a counter,
  e.g. `7c1e-1`), `"observation_kind": "image"`, a `frame_seq` and a
  `captured_at_monotonic_ns`.
* The `action` line is `"ok": true`, and its `receipt` names
  `"observation_id_before"` — the image the click was aimed at.
* A point past the edge of that image is refused rather than clamped onto it:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" '{"action":"mouse_move","x":99999,"y":10}'
```

  must answer `"error": "point_outside_observation"` with the image's size in the
  detail, and the pointer must not move at all.

## 5. The view does not walk

Ask the assistant to do several mutating actions in a row in one app — click, type,
click, scroll, click — without asking for a fresh screenshot in between. Fermix
re-derives its view from its own last image after each one.

The check images must stay on the same view: no drift left or right, no edge
creeping in, no strip of the screen sliding out. A view that walks a pixel or two
per action is the defect the fixed-point test in `geometry.rs` now pins, and seeing
it here means the test is measuring something narrower than reality.

## 6. Changing the display between a screenshot and a click

Ask for a screenshot. Before the next action, change the display arrangement — drag
one display in System Settings, or change its resolution or its scaled mode. Then
ask for a click on something in that screenshot.

* It must be refused with `stale_observation` and `geometry_changed`, and nothing
  may be clicked. A click that happens anyway has been computed from a geometry that
  no longer exists, which is the failure this refusal is for.
* A fresh screenshot and the same click must then work — and on a display whose
  MODE you just changed, that fresh screenshot is also what re-measures it. Ask for
  `windows` or an element list right after, and its coordinates must agree with the
  new screenshot rather than the old mode: a click on a listed window must land on
  that window.

## 7. Thirty seconds

Ask for a screenshot, then wait more than thirty seconds doing nothing, then ask for
a click on something in it.

* `expired_observation`, nothing clicked, and the sentence tells the model to look
  again. Then a fresh screenshot and the same click must work.
* Worth noting how often this costs a turn in ordinary use. The 30 s bound was
  chosen against 227 recorded actions (p95 20 s, about 1.3% over 30 s); if it bites
  more often than that in practice, the number is the thing to change.

## 8. What this check still cannot prove

* **Which world this machine is in.** The measurement is read from the frame, so the
  code does not care whether the capture answers at the backing scale or at 1x — but
  nobody has yet seen which one macOS gives here. If §1 and §2 pass, both are
  handled; the `scale` field in the screenshot reply says which one it was, and that
  is the number to write down.
* **That a pixel is exactly the right pixel.** `to_logical` rounds to a whole logical
  point because that is all enigo takes, so on a crop magnified past the point grid
  the finest aim is one point, not one image pixel. A click landing a pixel or two
  off the centre of a small target is that bound, not a defect.
* **Three displays, or a display hot-plugged mid-action.** The staleness check reads
  what the OS says before every addressed action, so it should refuse rather than
  misfire, but no test here has a third panel to prove it.

---

# Live check — semantic references and accessibility actions (M42 slice 4)

This slice gives every control a NAME. `elements` now answers what each control
is, what it holds, whether it is enabled, what it can do, whether its value can be
set, where it is, a short path of ancestor labels, and an `element_ref` the next
action can use. Two actions address a control instead of a point — `press` and
`set_value` — and a click may be addressed by reference too, in which case the
helper reads the control's bounds again at the moment it acts.

None of that moves the pointer, and that is the claim only a real machine can
test. Everything about REFUSING is already proved against the built helper in this
session (`observation_required`, `element_required`, `unknown_observation`,
`addressing_conflict`, `unknown_field` on `target_id`), and the revalidation, the
retain/release balance and the receipts are unit-tested against a scripted
application. **What needs a screen is whether a press actually presses, and
whether it leaves the person's keyboard alone while it does.**

Expected outcome in one line: with the fixture app in front and the person typing
continuously into TextEdit, `press` changes the fixture's state file, moves no
pointer, drops and inserts no character in TextEdit, and reports
`foreground_changed: false`; `set_value` verifies on a text field and does not on
a secure one; a disabled button is refused; relaunching the fixture makes every
old reference `stale_element`; and the support matrix at the end has a row per
control family the owner actually ran.

## 0. Preconditions

* The sidecar built from this branch, installed under `dev_local` exactly as §1 of
  the browser-capture check describes (stop the daemon first, atomic replace,
  compare the sha256), and Fermix on the matching branch — the handshake is
  exact-version.
* `CX=/Users/sujshe/projects/compux/native/compux/target/release/compux` and the
  `/tmp/cx.py` above, which now takes an `elements` reply before any action that
  names a control.
* **The fixture application**, which is what gives these steps an answer that does
  not come from a picture:

```sh
cd /Users/sujshe/projects/compux
./scripts/build_fixture_app.sh /tmp/FixtureApp

# The recording path, with no window and no grant: this must exit 0 before you
# trust anything the file says later.
/tmp/FixtureApp --self-test --state-file /tmp/fixture.json ; echo "exit=$?"

# Then the real thing. Leave it running, in front, for §1 to §5.
rm -f /tmp/fixture.json
/tmp/FixtureApp --state-file /tmp/fixture.json &
```

  `--self-test` drives the handlers in process. It shows no window and posts no
  input, so it proves the recording path without a window server or an
  Accessibility grant; the steps below are the half that needs both.
* **TextEdit open with an empty document, and your hands on the keyboard.** Steps
  1 and 2 ask you to keep typing while the helper acts. That is the test: an
  accessibility action must not take the focus, and the only way to see that it
  did is to lose a character.
* `watch -n1 cat /tmp/fixture.json` in a second terminal, or just `cat` it after
  each step. Every step below says which event it should add.

## 1. The list names things (fails fastest)

With the fixture app frontmost:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" '{"action":"elements"}'
```

* Every element carries `element_ref` (`e1`, `e2`, …), `role`, `label`, `enabled`,
  `actions`, `settable`, `bounds` and the click point `x`,`y`. A reply whose
  `element_ref` and `actions` are missing EVERYWHERE is one that could not read the
  target application's start time, so it offers no references rather than ones that
  would be refused the moment they were used — the controls are still listed with
  their click points. Report that if you see it; it should not happen on a healthy
  machine.
* **All four "Save" buttons are listed, and their `path` differs** — `Document`
  and `Sidebar` in AppKit, `Draft` and `Archive` in SwiftUI. Two identical labels
  that cannot be told apart is the failure this field exists to prevent; if any
  pair has equal or empty paths, say so and paste both entries. The SwiftUI pair
  is the one to watch: a hosting view with no group of its own publishes no
  ancestor label at all, and every control under it collapses to the window title.
* Every SwiftUI control's `path` should name `SwiftUI`, as every AppKit one names
  `AppKit`. If the SwiftUI column's paths are all empty, that box is not
  publishing itself and the comparison between the two halves is not meaningful.
* The buttons list `"actions": ["press"]` and `"settable": false`; the text field
  lists `"actions": []` and `"settable": true`. Nothing is inferred from a role —
  if a button reports `settable: true` here, that is the application saying so.
* The DISABLED button is listed with `"enabled": false`, not omitted.
* The secure field is listed, and it carries **no `value`** while the ordinary
  text field carries the text it holds.
* A `truncated` key means the walk stopped early (`"nodes"`, `"depth"` or
  `"time"`). On this window it should be absent. On a large application it may
  not be, and that is the number worth writing down.

## 2. A press presses, and takes nothing from you

Keep typing into TextEdit — a steady stream of the same letter is easiest to
check. From the other terminal, press the fixture's AppKit button by reference:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" '{"action":"press","element_ref":"e1"}'
```

The script takes a fresh `elements` for that press and prints it, so the reference
it resolves is one from THAT listing — which is why this single-argument form is
safe even though §1 ran in a different sidecar. Read the `elements` line it prints
to see which control you just named; if it is not the one you meant, run the
interactive form and press a reference you picked yourself:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX"
{"action":"elements"}
{"action":"press","observation_id":"<the id it printed>","element_ref":"e4"}
```

* `"ok": true`, `receipt.input_method` is `"ax"`, `receipt.dispatch` is `"sent"`,
  `receipt.effect` is `"not_observed"` and **`receipt.foreground_changed` is
  `false`**. If that last field is ABSENT, the accessibility API would not say
  which application was in front, either before or after — the helper leaves the
  question unanswered rather than guessing `false`. Note it: your eyes on TextEdit
  are then the only evidence for that row of the matrix.
* `/tmp/fixture.json` gains one event: `{"control":"appkit.button","action":"press"}`.
* **The pointer did not move.** Watch it. A press that warps the cursor is this
  slice failing.
* **TextEdit lost nothing.** No dropped letter, no letter arriving in another
  window, no focus ring moving. If a character went missing, note which control
  it was and mark that family `failed` in the matrix.

Repeat for each control family of the fixture, in BOTH toolkit groups (the AppKit
column and the SwiftUI column), and note what the state file records:

| Control | Ask for | The file should record | Recorded by |
|---|---|---|---|
| button | `press` | `press` | the control's own action |
| checkbox | `press` | `toggle` with `on` | its value, watched |
| pop-up button | `press` | the menu opens (no event until you pick) | its value, watched |
| text field | `set_value` | `set_value` with your text | its value, watched |
| secure field | `set_value` | `set_value` with a `length` and no text | its value, watched |
| disabled button | `press` | **nothing** — see §4 | the action, which must not run |

**Why two mechanisms, and what a silence means.** A press really runs the
control's action: `AXPress` on an AppKit button goes through `performClick:`. A
value set does NOT — `AXUIElementSetAttributeValue(AXValue)` writes the string and
sends nothing — so the AppKit half SAMPLES its controls four times a second and
records a value that changed, however it changed. The SwiftUI half cannot be
sampled from outside, so its controls use bindings whose setter records.

That difference matters when a cell comes back empty. An AppKit value that does
not appear in the file within a second means the value never reached the control.
A SwiftUI value that does not appear may instead mean SwiftUI did not route the
accessibility setter through its binding — a real limitation of that toolkit, and
exactly the kind of thing the matrix exists to record. Say which of the two you
saw; the reply's own `verified` flag settles it, because it is a read-back of the
control rather than of the file.

The pop-up is the one to watch for a foreground change: opening a menu is exactly
the kind of thing that takes the front. If `foreground_changed` comes back `true`
there, that is a truthful report, not a bug — record it in the matrix.

## 3. `set_value` verifies, and a secure field cannot

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" \
  '{"action":"set_value","element_ref":"e3","value":"written by compux"}'
```

(Again, `e3` is whatever the `elements` line the script prints calls the field you
mean. The references are numbered in walk order and that order is the
application's, not this document's.)

* On the TEXT field: `"ok": true`, `"verified": true`, `receipt.effect` is
  `"verified"`, and `"value"` echoes what the field now holds. The text is visible
  in the window, and the state file records it.
* On the SECURE field: `"ok": true`, `"verified": false`, `receipt.effect` is
  `"not_observed"`, and **there is no `value` on the reply at all**. The state
  file records a `length` and no text. A secure field reads back masked, so it can
  never verify — that is the design, not a failure.
* On a BUTTON (not settable): `ax_action_unsupported`, `receipt.dispatch` is
  `"not_sent"`, and the sentence tells you to type or paste instead. Nothing is
  typed, nothing is clicked, and the state file gains no event.
* Every refusal so far carries `"dispatch": "not_sent"`. **On a machine with no
  Accessibility grant at all, so does every attempted press**: the platform answers
  that the API is disabled, which means nothing left the helper, and the receipt
  must say so rather than `sent`. Worth one deliberate run with the grant revoked.

## 4. The refusals, on real controls

Each of these must add NOTHING to the state file. Check it after every one.

* **A disabled button**: `press` on it answers `element_disabled` with
  `dispatch: not_sent`. If the file gains an `appkit.disabled_button` event, a
  press reached a control that said it was disabled — report that; the handler is
  there precisely so it cannot happen silently.
* **A control that cannot be pressed by name**: `press` on the text field answers
  `ax_action_unsupported` and says to click it instead. **The helper must not
  click it.** Nothing in the file, nothing in the window.
* **A stale reference.** This one needs ONE sidecar across the whole sequence: an
  id from a second run of the script was never minted by that process and answers
  `unknown_observation`, which proves nothing about staleness. Start the script
  with no arguments and type the lines:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX"
# then, at the prompt:
{"action":"elements"}
#   ... note the observation_id it prints. Now QUIT AND RELAUNCH the fixture app,
#   ... within thirty seconds (past that it is expired_observation, not stale), then:
{"action":"press","observation_id":"<the id it printed>","element_ref":"e1"}
```

  It must answer `stale_element` with `dispatch: not_sent`. This is the case a pid
  alone would get wrong — the relaunched fixture may well take the same pid — so
  it is worth doing twice. If it answers `unknown_observation` you are in a second
  sidecar; if `expired_observation`, the relaunch took longer than the thirty
  seconds and the step needs redoing, not reporting.
* **Both addressing forms at once**: a click carrying `x`, `y` AND an
  `element_ref` answers `addressing_conflict`, and nothing is clicked.

## 5. A click by reference lands where the control IS

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" \
  '{"action":"left_click","element_ref":"e1"}'
```

* It clicks the control, and the state file records the press.
* `receipt.input_method` is `"foreground_hid"`, not `"ax"`: a click by reference is
  still a click, and the receipt says so.
* Then MOVE the fixture window between the listing and the click — one sidecar
  again, because both halves must be in the same observation table:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX"
{"action":"elements"}
#   ... now DRAG the fixture window a few hundred points across the screen, then:
{"action":"left_click","observation_id":"<the id it printed>","element_ref":"e1"}
```

  The click must land on the control in its NEW place, because the bounds are read
  again at that moment. A click that lands where the control used to be is the
  defect this addressing exists to remove.

## 6. Through Fermix, once

Ask the assistant to do something in the fixture app that is best served by
pressing a named control ("tick the AppKit checkbox in the fixture window"). It
should take an element list and press by reference rather than aiming at pixels.
Then ask it to do the same while you type into TextEdit; the answer must be
correct and your typing must be untouched.

## 7. A control in a browser or an Electron app

The hardest family, and the one the matrix is really for. With Chrome in front,
take `elements`, then press a link or a button by reference.

* Chrome builds its accessibility tree lazily. A first `elements` that comes back
  empty with an `ax_activation` note and a second that does not is the settle poll
  working; a `truncated: "time"` there is worth recording.
* A `press` that answers `ax_action_unsupported` on something that plainly looks
  like a button is a TRUE answer about that control: Chromium publishes many
  elements with no `AXPress`. Record the family as `failed` and click it instead —
  the point of the matrix is to know which families can be named and which cannot.

## 8. The support matrix

Fill one row per combination you actually ran. **A cell nobody ran stays
`unqualified`** — that is the honest value and the reason the column exists.
`qualified` means it did the thing, changed the state the application owns, and
reported `foreground_changed: false`. `failed` means any of those three did not
hold; say which in the note.

| OS version | App / toolkit | Control family | Action | Result | Note |
|---|---|---|---|---|---|
| | FixtureApp / AppKit | button | `press` | unqualified | |
| | FixtureApp / AppKit | checkbox | `press` | unqualified | |
| | FixtureApp / AppKit | text field | `set_value` | unqualified | |
| | FixtureApp / AppKit | secure field | `set_value` | unqualified | |
| | FixtureApp / AppKit | disabled button | `press` (refused) | unqualified | |
| | FixtureApp / AppKit | pop-up button | `press` | unqualified | |
| | FixtureApp / SwiftUI | button | `press` | unqualified | |
| | FixtureApp / SwiftUI | checkbox | `press` | unqualified | |
| | FixtureApp / SwiftUI | text field | `set_value` | unqualified | |
| | FixtureApp / SwiftUI | secure field | `set_value` | unqualified | |
| | FixtureApp / SwiftUI | disabled button | `press` (refused) | unqualified | |
| | FixtureApp / SwiftUI | pop-up button | `press` | unqualified | |
| | FixtureApp / AppKit | two "Save" buttons | `path` tells them apart | unqualified | |
| | FixtureApp / SwiftUI | two "Save" buttons | `path` tells them apart | unqualified | |
| | TextEdit / AppKit | text area | `set_value` | unqualified | |
| | Finder / AppKit | toolbar button | `press` | unqualified | |
| | Safari / WebKit | link | `press` | unqualified | |
| | Chrome / Chromium | link | `press` | unqualified | |
| | Chrome / Chromium | form field | `set_value` | unqualified | |
| | an Electron app | button | `press` | unqualified | |

## 9. What this check still cannot prove

* **That a press is invisible to the application.** An application can tell an
  `AXPress` from a click if it looks, and some will behave differently. The state
  file proves the handler ran; it cannot prove the application could not tell.
* **That the foreground never moves.** `foreground_changed` is read from the
  accessibility API before and after, and a platform that will not answer reports
  `false` rather than inventing a change. So a `false` on an application whose
  accessibility is half-implemented is weaker evidence than a `false` on the
  fixture. Your eyes on TextEdit are the stronger test.
* **A control that moves DURING the action.** The bounds are read at the moment of
  the action, which closes the window between the listing and the click, not the
  one inside the click itself.
* **Anything about a background window.** Every action here still runs under the
  same courtesy wait and the same input seat as a click. Window-scoped traversal
  and acting on a window that is not in front need a bound target, which is the
  next slice.

---

# Live check — one action with its check, settled, and timed (M42 slice 6)

> Predates protocol 13: `cx.py` now says hello at 13, not the 10 below.

**What this is for.** An action's check image used to be captured the instant the
input left, with no wait for the application to react: a click on anything that
repaints in more than a few milliseconds came back showing the screen BEFORE the
change, which reads as "the click did nothing" and costs a model turn. A zoomed
action then cost a second round trip to get its crop, and `wait_for_change`
returned a third frame that may show something else again.

Protocol 10 answers all three. `check` replaces `screenshot_after` on the wire:
`image` returns the view the action was aimed in — its crop, not the whole screen —
waited on until it has stopped moving, and encoded from the sample that proved it.
"Stopped moving" is two consecutive equal samples AND either a change already seen
or 300 ms of quiet since the input: two equal samples alone would call an
application that starts repainting a poll later "unchanged", which is the same
misleading check by another route. `semantic` re-reads the control an `element_ref` named instead of
photographing it. `none` is the receipt alone. The receipt says which evidence it
carries and what each phase cost.

**Only the owner can prove:** that a slow-repainting control comes back repainted;
that `settle` reads `stable` on an ordinary control and `timeout` over a playing
video, both inside 1.5 s; that `/pause` during a settle returns at once with the
input still reported as sent; and what `timings_ms` actually reads on this machine
— which is the input to the copy-and-encode work the performance specification
leaves deferred until these numbers say it is worth doing.

## 0. Preconditions

* The sidecar built from this branch (`cd native/compux && cargo build --release`),
  `CX` pointing at it, and `/tmp/cx.py` from the held-input check above — which
  now says hello at **protocol 10**. A sidecar that answers 9 is the old one.
* **Every action here names its check explicitly.** `cx.py` sends the body you
  type, and Fermix is the half that fills `check` in by rule, so an action typed
  without one brings nothing back at all. That is the new default and it is
  correct: `{"action":"left_click","x":400,"y":300}` now answers a bare
  `{"ok":true}` with a receipt.
* Steps 1 to 4 drive the sidecar directly and need Screen Recording and
  Accessibility on the launching terminal. Step 6 goes through Fermix.
* **Steps 2 to 5 post REAL input to the machine you are sitting at**, and step 5
  clicks FORTY times. Step 1 is the only one that cannot: every request in it is
  refused before anything is dispatched. So choose a target deliberately — empty
  desktop, or a scratch window — close anything you care about, and **never leave
  one of these running unattended**. That a click dispatches correctly is proved in
  the test suite against a recording platform; these steps exist for the half only a
  real screen can show.

## 1. The field that was replaced is refused (10 seconds, fails fastest)

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" \
  '{"action":"left_click","x":400,"y":300,"screenshot_after":true}'
```

* `"error": "unknown_field"`, and the detail names `check` and its three kinds.
  **Nothing is clicked** — `receipt.dispatch` is `not_sent`. A build that still
  sends the old field gets this rather than a silent action with no evidence, which
  is the whole reason it is refused instead of ignored.
* Two more that must be refused before anything is dispatched:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX" \
  '{"action":"left_click","x":400,"y":300,"check":"semantic"}' \
  '{"action":"left_click","x":400,"y":300,"check":"bogus"}'
```

  The first is `check_unsupported` saying a semantic check re-reads a control and
  this click names a point; the second is `check_unsupported` naming the three
  kinds. Neither clicks anything.

## 2. A control that repaints slowly comes back repainted

This is the defect the slice exists for. There are TWO shapes of it and they fail
differently, so run both if you can find them:

* **slow to FINISH** — the repaint starts at once and goes on for a while. Two
  equal samples catch it, and this is what the old code got wrong by capturing
  immediately.
* **slow to START** — nothing happens for a few hundred milliseconds and then the
  view changes. This is the one the quiet window is for: without it the first two
  looks would both show the view as it was, and the check would say `stable`,
  `changed: false` of a click that worked. A menu that opens after a beat, a button
  whose handler does a round trip, a window that appears late.

Any of these will do; use the one you have:

* a Finder window's sidebar item that loads a large folder;
* a browser tab's Reload button on a heavy page;
* the fixture app from the slice-4 check, with its button pressed by point.

Take a screenshot, pick the control's point out of it, and click it with an image
check — one sidecar, so the click names the image you read the point in:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX"
{"action":"screenshot"}
#   ... read the control's point out of the image, then:
{"action":"left_click","observation_id":"<the id it printed>","x":<x>,"y":<y>,"check":"image"}
```

* The reply carries an image, and **that image shows the screen AFTER the repaint**
  — the folder loaded, the page reloading, the button in its pressed-through state.
  Write the base64 to a file and open it if you cannot tell from the numbers:
  `python3 -c 'import json,sys,base64;d=json.load(sys.stdin);open("/tmp/check.png","wb").write(base64.b64decode(d["data"]))'`.
  An image showing the screen as it was before the click is this step failing, and
  it is the only step here that cannot be argued about.
* `receipt.check.settle` is `"stable"`.
* `receipt.check.changed` is `true`: the view moved on from the image you acted in.
  On a control whose click changes nothing visible it is `false`, and that is
  evidence about the view rather than a verdict on the click.
* **On the slow-to-START control, `changed` must still be `true`.** A `false` there
  is this step failing, and the reply's `timings_ms.settle` says why: a settle that
  finished in well under 300 ms did not wait for the repaint to begin.
* An action that really changes nothing costs that window once — about 300 ms of
  `settle`, plus its looks. That is the price of the line above being trustworthy.
* The image is the CROP of the observation you named. On a full screenshot that is
  the whole display as PNG; do the same thing again from a zoomed screenshot
  (`{"action":"screenshot","region":{...}}`) and the check comes back as that same
  rectangle, as JPEG, at the zoom you were working at — one reply, where the old
  build needed a second request to get it.

## 3. `stable` on an ordinary control, `timeout` over a video

Open a video and start it playing. Full screen is easiest; a window works if you
crop to it.

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX"
{"action":"screenshot"}
{"action":"left_click","observation_id":"<id>","x":<a point over the playing video>,"y":<y>,"check":"image"}
```

* `receipt.check.settle` is `"timeout"`. A playing video never agrees with itself,
  so the settle runs to its cap and returns the last sample. **That is an
  observation state, not a failure, and never a reason to send the input again** —
  the image is still a real frame of the screen.
* **The honest bound is 1.5 s plus one poll plus one capture.** The cap is checked
  AFTER a look has been taken and hashed, so the last one always runs past it: add
  `receipt.timings_ms.settle` and `receipt.timings_ms.capture` (the settle's own
  looks are counted in `capture`) and the sum should sit just above 1500, not near
  2500. Much more than that means the cap is not binding, which is the one thing
  here that would eat a caller's deadline.
* The same click over a still part of the screen reads `stable`. Both on one
  machine, minutes apart, is the comparison worth recording.

## 4. A pause during a settle returns at once

The pause has to arrive WHILE the settle is polling, which `cx.py` cannot do —
it writes one line and then blocks reading the reply. This one sends the pause
from a second thread, a tenth of a second after the click:

```sh
cat > /tmp/cxpause.py <<'PYEOF2'
import json, os, subprocess, sys, threading, time

side = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                        env=os.environ.copy(), text=True, bufsize=1)
lock = threading.Lock()

def send(frame):
    with lock:
        side.stdin.write(json.dumps(frame) + "\n")
        side.stdin.flush()

def recv():
    reply = json.loads(side.stdout.readline())
    if "data" in reply:
        reply["data"] = "<%d base64 bytes>" % len(reply["data"])
    return reply

send({"type": "request", "request_id": "r1", "action": "hello",
      "protocol_version": 11, "deadline_ms": 10000})
hello = recv()
envelope = {"sidecar_generation": hello["sidecar_generation"],
            "session_generation": 1, "authorization_generation": 1}

shot = {"type": "request", "request_id": "r2", "action": "screenshot",
        "deadline_ms": 30000}
shot.update(envelope)
send(shot)
image = recv()

click = {"type": "request", "request_id": "r3", "action": "left_click",
         "observation_id": image["observation_id"], "x": int(sys.argv[2]),
         "y": int(sys.argv[3]), "check": "image", "mutation_seq": 1,
         "deadline_ms": 30000}
click.update(envelope)

started = time.monotonic()
threading.Timer(0.1, lambda: send({"type": "control", "request_id": "c1",
                                   "action": "pause"})).start()
send(click)

for _ in range(2):
    reply = recv()
    print("%6.0f ms  %s" % ((time.monotonic() - started) * 1000, json.dumps(reply)))

side.stdin.close()
PYEOF2

COMPUX_DISCLAIMED=1 python3 /tmp/cxpause.py "$CX" 400 300
```

Point it at something that repaints for a while, so the pause really lands inside
the settle rather than after it.

* The `control_ack` comes back at once, and the click's own reply follows it
  **well inside the settle's 1.5 s cap** — the settle sleeps through the gate, so a
  pause ends it rather than running it out.
* The click answers `"error": "cancelled"`.
* **Its receipt still says `dispatch: "sent"`.** The input went out; the evidence
  did not. Those are two facts and the receipt reports them separately, so the model
  must not be told the action failed — this is the rule the whole receipt design
  exists for, and the one a live run is the only proof of.
* There is **no `check` on that receipt at all**. Evidence that could not be
  obtained is claimed by nobody.
* The same thing through Fermix — `/pause` during a slow computer-use action — must
  read the same way to the person: the action stops promptly and nothing says it
  failed to act.

## 5. Twenty clicks and twenty zoomed clicks, timed

This is the measurement the deferred encode work is decided on, so it is worth
running properly: one sidecar, the same target, no other load on the machine.

```sh
cat > /tmp/cxtime.py <<'PYEOF2'
import json, os, subprocess, sys

side = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                        env=os.environ.copy(), text=True, bufsize=1)
seq = [1]

def send(frame):
    side.stdin.write(json.dumps(frame) + "\n")
    side.stdin.flush()

def recv():
    return json.loads(side.stdout.readline())

send({"type": "request", "request_id": "r1", "action": "hello",
      "protocol_version": 11, "deadline_ms": 10000})
hello = recv()
envelope = {"sidecar_generation": hello["sidecar_generation"],
            "session_generation": 1, "authorization_generation": 1}

def act(body):
    seq[0] += 1
    frame = {"type": "request", "request_id": "r%d" % seq[0], "deadline_ms": 30000,
             "mutation_seq": seq[0] - 1}
    frame.update(envelope)
    frame.update(body)
    send(frame)
    return recv()

# argv: CX, x, y, rounds, and an optional region "x,y,w,h" for the zoomed run.
x, y, rounds = int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
shot_body = {"action": "screenshot"}
if len(sys.argv) > 5:
    rx, ry, rw, rh = (int(n) for n in sys.argv[5].split(","))
    shot_body["region"] = {"x": rx, "y": ry, "w": rw, "h": rh}

print("| # | input | settle | capture | encode | total | settle | changed | bytes |")
print("|---|---|---|---|---|---|---|---|---|")
for round in range(1, rounds + 1):
    shot = act(shot_body)
    click = act({"action": "left_click", "observation_id": shot["observation_id"],
                 "x": x, "y": y, "check": "image"})
    if not click.get("ok"):
        print("| %d | %s |" % (round, click.get("error")))
        continue
    t = click["receipt"]["timings_ms"]
    check = click["receipt"]["check"]
    total = t["input"] + t["settle"] + t["capture"] + t["encode"]
    print("| %d | %d | %d | %d | %d | %d | %s | %s | %d |" % (
        round, t["input"], t["settle"], t["capture"], t["encode"], total,
        check.get("settle"), check.get("changed"), len(click.get("data", ""))))

side.stdin.close()
PYEOF2

# Twenty full-screen clicks. This CLICKS, twenty times, at the point you give it:
# pick one over empty desktop or a scratch window, and watch it run.
COMPUX_DISCLAIMED=1 python3 /tmp/cxtime.py "$CX" 400 300 20

# Twenty zoomed ones, which click twenty MORE times: the coordinates are pixels in
# the CROP, so pick them from a screenshot of that region first.
COMPUX_DISCLAIMED=1 python3 /tmp/cxtime.py "$CX" 120 90 20 200,150,480,360
```

Paste both tables here, with the machine and the display arrangement beside them:

**Full-screen checks** — machine: , display: 

| # | input | settle | capture | encode | total | settle | changed | bytes |
|---|---|---|---|---|---|---|---|---|
| | | | | | | | | |

**Zoomed checks** — region: 

| # | input | settle | capture | encode | total | settle | changed | bytes |
|---|---|---|---|---|---|---|---|---|
| | | | | | | | | |

What to read out of them, and what each answer would mean:

* **`capture` dominates** — the frame grab is the cost, and a settle needs at least
  two of them. The lever is capturing less, not encoding less.
* **`settle` dominates** — the waiting between looks, and the hashing that decides
  whether to stop. The hash reads the crop's raw pixel rows in place, about 10 ms
  for a whole 3840x1080 frame; the first version downscaled a COPY of the crop to a
  256x256 thumbnail instead and cost around 250 ms a sample, more than the capture
  beside it, which is why it is gone (`cargo test --release the_hash_costs --
  --nocapture` re-takes that measurement). If `settle` still dominates here, it is
  the 50 ms poll interval and the number of looks, not the hash.
* **`encode` dominates** — then the copy-and-encode work the performance
  specification lists is worth doing, and this is the table that says so.
* **A zoomed check is not cheaper than a full one** — the crop is taken from a
  whole frame either way, so only the encode shrinks. If the difference is small,
  cropping is not the latency lever it looks like.

## 6. Through Fermix, once each

* An ordinary click: the result names the check it got, and the image is the view
  the model acted in.
* A `press` by reference: Fermix asks for a `semantic` check, so the result says
  what the control reads NOW — which control it was (`label`), its role, whether it
  is enabled, and its value unless it is a secure field — and there is no image at
  all. A secure field's LABEL is fine; its value must not appear anywhere. A control
  that went away between the action and the read says only that it is not there.
* A click that changes nothing visible: the result says so in one sentence and
  says plainly that it is not a reason to repeat the action. Three of those in a
  row and the session says so and names the ways out.

## 7. What this check still cannot prove

* **That the settle waits long enough for every application.** 1.5 s is a cap, not
  a promise: an application that repaints in two seconds returns `timeout` with a
  frame from the middle of its repaint, and the receipt says so honestly. Whether
  that is often enough to matter is what step 5's tables are for.
* **That the settle's rule holds for every application.** Two equal samples plus
  either a seen change or 300 ms of quiet is a heuristic, and an application that
  repaints in stages can be still between two looks, or start later than the window
  allows. What the hash itself cannot miss is a changed pixel: every pixel of the
  rectangle is read, so a one-pixel change flips it. If a real control fools it,
  the number to change is `SETTLE_QUIET_MS`, and this step is where that is decided.
* **Anything about a display this machine does not have.** Every number above is
  this panel's; a Retina panel at a scaled mode, or two displays of different
  backing scales, are their own rows.

---

# Live check — one window, bound (M42 slice 5)

Everything in this slice is a promise about somebody else's window, and no unit
test can keep any of them: whether a covered window is really still captured,
whether the badge really sits on the right window and really takes no focus,
whether Stop on it really stops a drag when the daemon is suspended. The seams are
proved without a screen (`window_server.rs`, `window_frames.rs`, `target.rs`,
`indicator.rs`); this is the half that needs a person.

Expected outcome in one line: with one window bound, the helper sees it even when
something covers it, refuses to click through whatever is in front, shows the
person a badge that follows the window and never takes their focus, and stops on
that badge's Stop even when the daemon cannot answer.

> **Steps 3, 5, 6, 7 and 8 POST REAL INPUT and every step from 2 on STARTS A REAL
> CAPTURE STREAM of one window.** Nothing here may be run by an agent. Run it
> yourself, at the machine, with the fixture app and TextEdit open and nothing
> confidential on screen.

## 0. Preconditions

* **Build both halves.** `cd native/compux && cargo build --release` for the
  helper, and the indicator from its own repository half
  (`scripts/build_app.sh`); the badge's own steps are in
  [`native/indicator/LIVE_CHECK_INDICATOR.md`](native/indicator/LIVE_CHECK_INDICATOR.md),
  which is where its panel, its status item and its `--self-test` are checked. Run
  that file FIRST: if the badge does not come up on its own, nothing below can.
* **`compux-indicator` must sit beside the helper.** It is resolved from the
  running executable's own directory, so a `cargo build` tree needs it copied into
  `native/compux/target/release/` and a bundle needs it in
  `Fermix.app/Contents/MacOS/`. `hello` says which it found — see step 1.
* **The fixture app** (`scripts/build_fixture_app.sh`, slice 4) is the target for
  every step. **TextEdit** is the canary: it is what you type into to prove the
  badge and a background action take nothing from you.
* **Screen Recording and Accessibility** on the launching terminal, as every
  earlier section needs. A bound window additionally needs Screen Recording for
  the STREAM, which is a different prompt from the one a `screenshot` raises on
  some versions. The helper now says this in its own code: a selection that
  answers **`screen_recording_not_granted`** is the grant and nothing else, and
  the remedy is System Settings, Privacy & Security, Screen Recording, then a
  restart of the helper. `capture_unavailable` is a different fault and step 2
  says what to do about it. On macOS 27.3 a terminal not already in Accessibility
  takes the grant under System & App Protection Override, as the slice-2 section
  says: the fixture app at **At Any Time**, or Bypass System Protections for the
  sitting. macOS's own control indicator may appear; it is not the badge. Write
  down which pane the grant came from.
* `cx.py` from the slice-2 section drives everything below and takes
  `select_target` like any other action. Every `select_target` here names
  `"mode":"visual"`: one without a mode is `invalid_argument` and binds nothing.
  Keep ONE sidecar for a whole step: a target is per process, and a second run of
  the script binds nothing the first one bound.

## 1. The handshake says what this build can do (10 seconds, fails fastest)

```sh
CX=/Users/sujshe/projects/compux/native/compux/target/release/compux
printf '{"type":"request","request_id":"r1","action":"hello","protocol_version":13,"deadline_ms":10000}\n' \
  | COMPUX_DISCLAIMED=1 "$CX" | python3 -m json.tool
```

It must say `"protocol_version": 13`, and its `capabilities` must carry
`"targets": true`, a `"target_modes"` that names `"visual"`, `"capture_methods":
["display", "window"]` and **`"indicator": "present"`**. `"missing"` means the
badge is not beside the binary and every step below will refuse
`control_surface_unavailable`; fix that before going on. `actions` must list
`select_target` and `release_target`.

## 2. A window binds, and its first frame arrives

**This starts a capture stream of the fixture window.** Bring the fixture app to
the front, then:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX"
# at the prompt, one line at a time:
{"action":"windows"}
#   ... read the fixture app's `id` out of that list, then:
{"action":"select_target","window_id":<id>,"mode":"visual"}
```

What to look at, in order:

* the reply carries `target_id: "t1"`, `"target_mode": "visual"`, the app and
  title you expect, `"identity": null` (the fixture is built here, and a local
  build's signature, ad hoc or none, proves nothing: PROTOCOL.md §10.1),
  `methods`, and an `ax_binding`. **`"bound"` is what you want**: `ambiguous`
  means two of the fixture's accessibility windows named its window id (note it),
  `unavailable` means none did, or its id could not be read (note it — step 5
  depends on it);
* it carries a picture — `width`, `height`, `observation_id` — and those
  dimensions are the WINDOW's, not the display's. Decode the image and confirm it
  is the fixture window and nothing around it;
* **write down how long the reply took.** That is the stream's first frame, and it
  is the number that decides whether binding a window is usable at all;
* **the badge is now on screen**, at the window's upper left. Leave it.

**If `select_target` hangs for about five seconds and then refuses**, the first
suspect is not the grant. `shareable_content()` asks `SCShareableContent` what is
capturable and blocks the calling thread on a completion handler, and **it is
unverified which queue ScreenCaptureKit delivers that completion on**. If it is
the main queue, and the request came in on the helper's main thread, the wait and
the delivery are the same thread and the five seconds is a self-deadlock that ends
at `HANDSHAKE_MS`, not a slow window server. What to try, in order: run the same
selection with the helper started fresh and nothing else in flight (if it succeeds
only sometimes, it is a race and not a deadlock); then check whether the refusal
is exactly "the window server did not say what is capturable in time" every time,
which is the deadlock's signature. If it is, the fix is to drive that call from a
worker thread rather than to lengthen the wait — say so and stop rather than
raising the constant.

**A picture the wrong size, or a refusal naming two scales.** A reply of
`capture_geometry_mismatch` means the surface that came back is not the shape this
window is: the refusal carries the frame's pixels, the window's points and both
measured ratios. Copy the numbers into the report — they are what says whether the
surface request (window points x the display's backing scale) was honoured on this
panel.

## 3. The badge takes nothing from you

**Real input, by you, not by the helper.** With the target still bound, click into
TextEdit and type a sentence. Every character must land in TextEdit. The badge
must not come to the front, must not steal the caret, and must not appear in the
Cmd-Tab list.

Then drag the fixture window a few hundred points across the screen. The badge
must follow it within about a quarter of a second, and must not lag behind by more
than that. Move another window over the fixture's upper-left corner: the badge
must **hide**. Move it away: the badge must come back.

## 4. A covered window is still seen, and a click on it is refused

Put a large window (a browser, Finder) fully over the fixture window, so none of
the fixture is visible. Then, in the same `cx.py` session:

```
{"action":"screenshot","target_id":"t1"}
```

The image must still be the fixture window, complete. That is the whole point of
the slice; if it is the covering window, or blank, stop and report it.

Now aim at a control in that image and click it:

```
{"action":"left_click","target_id":"t1","x":<x>,"y":<y>,"check":"image"}
```

It must be refused **`target_obstructed`**, and the detail must name the window
that is in front. Nothing must move: the covering window must not have been
raised, lowered or activated, and the pointer must not have moved.

## 5. A covered window's controls are still pressed, by name

**Real input.** Still fully covered:

```
{"action":"elements","target_id":"t1"}
#   ... find a button of the fixture window, then:
{"action":"press","target_id":"t1","element_ref":"<ref>","check":"semantic"}
```

* the listing must contain the fixture WINDOW's controls and nothing from the
  application's other windows;
* the press must land — the fixture records it — with `input_method: "ax"`, the
  pointer must not move, and the covering window must stay in front;
* if step 2 said `ax_binding: "unavailable"`, `elements` here answers
  `ax_binding_unavailable` instead. That is correct behaviour and a finding: write
  down which application it was.

## 6. A window that moved is not clicked where it was

**Real input.** Uncover the fixture window.

```
{"action":"screenshot","target_id":"t1"}
```

Now **drag the fixture window** a few hundred points, and then send a click at a
coordinate you read in that image, naming that image:

```
{"action":"left_click","target_id":"t1","x":<x>,"y":<y>,"observation_id":"<the observation_id that screenshot answered>","check":"image"}
```

Name it: a click that names no image makes `cx.py` take a fresh screenshot of the
moved window first, and a click aimed in that one rightly lands, which would read
as the bug described below. Send it within 30 seconds of the screenshot: past that
the image has expired and the click is `expired_observation`, which proves nothing
here.

It must be refused **`stale_observation`** with the detail `geometry_changed`, and
nothing may be clicked. Send the same click without its `observation_id`: `cx.py`
takes a fresh screenshot first, and the click must land.

This is the step that proves the mapping is built from the window server's bounds
rather than from the frame's own content rectangle. That rectangle is
surface-relative — it says the same thing wherever the window sits — so a build
that read it as the window's position would pass every other step in this file and
fail only here, by never refusing. **A click that lands after the drag, with no
refusal, is that bug and not a pass.**

Then the other half: **do nothing at all** to the fixture window and send an
action with `check: "image"` that changes nothing (a click on empty space inside
it). The check must come back `settle: stable` with `changed: false` — NOT
`effect: unknown`. An unchanged window reports idle frames rather than pixels, and
"the window server says nothing changed" is an answer; a timeout here means the
idle path is not being credited.

## 7. Stop on the badge halts a long drag with the daemon suspended

**This is the step the whole slice exists for, and it posts real input.** Start a
long drag inside the fixture window, then suspend the process driving it and press
**Stop** on the badge.

```sh
# in one terminal, with the target bound, start a slow drag:
{"action":"left_click_drag","target_id":"t1","from":{"x":<x1>,"y":<y1>},"to":{"x":<x2>,"y":<y2>}}

# in another, the instant it starts:
kill -STOP $(pgrep -f 'cx.py')
```

With the driver suspended, press **Stop** on the badge. The drag must stop within
a moment, the left button must come back **up** (nothing on the desktop is still
dragging), and `kill -CONT` on the driver must then show the action answered
`cancelled` with a receipt that says what it had dispatched. This proves the
badge's buttons reach the helper's gate with no daemon in the path.

Repeat with **Pause** and then **Resume**: the badge must read `paused` while it
is paused, and `working` again after.

## 8. Minimize, close, relaunch

Each of these, with the target still bound, and each must answer its own typed
error and nothing else:

* **minimize the fixture window** → `{"action":"screenshot","target_id":"t1"}` is
  `target_minimized`, and the badge reads `unavailable` with no bounds;
* **close the window** → `target_unavailable`;
* **quit and relaunch the fixture app**, then act on `t1` → `target_unavailable`,
  *even if the new process has the same pid*. That is the start-time half of the
  binding, and it is the one nothing else can catch.

## 9. Twenty cycles, and nothing left behind

```sh
# Before: note the numbers.
pgrep -f compux-indicator | wc -l
ps -o rss= -p $(pgrep -f 'release/compux' | head -1)
```

Then, in ONE `cx.py` session, twenty times:

```
{"action":"select_target","window_id":<id>,"mode":"visual"}
{"action":"release_target"}
```

Afterwards, with the sidecar still running:

* `pgrep -f compux-indicator | wc -l` must be **0**. One left behind is a zombie
  or an unreaped child and is a defect;
* the sidecar's RSS must be within a few MB of what it was. A bound window holds
  at most four frames' worth — the stream's `queueDepth` of three plus the one
  copy the slot keeps — and twenty cycles must not accumulate;
* `sudo lsof -p <sidecar pid> | grep -ci screencapture` (or Activity Monitor's
  Open Files) must not have grown.

Then quit the sidecar and confirm no `compux-indicator` survives it.

## 10. Three numbers this check decides

Each of these is a constant chosen against a documented behaviour with no promised
cadence, and each has one live symptom. If you see the symptom, change the number
here rather than working around it.

* **`SILENCE_LIMIT_MS` (5 s, `window_frames.rs`).** A stream that says nothing at
  all for this long stops being trusted, because otherwise a stream that quietly
  died answers its last picture as the present forever. The header documents an
  idle sample for an unchanged window but promises no interval, so the symptom of
  a bound that is too tight is **`capture_unavailable` on a window nobody is
  touching** — leave the fixture window alone for ten seconds, then take a
  screenshot of it. It must still answer a picture.
* **`FENCE_WAIT_MS` (400 ms, `target.rs`).** How long an after-action look waits
  for a frame past the fence. Too short shows up as `effect: unknown` with the
  dispatch preserved — a truthful answer, but a useless one if it is common.
* **`LETTERBOX_TOLERANCE_PIXELS` (2 px, `target.rs`).** How far the content may
  fall short of filling the surface before the mapping is refused
  `capture_geometry_mismatch`. A materially inset surface must be refused; a
  surface a pixel short of the window's rounded point size must not. The symptom
  of too tight is a **selection that refuses a perfectly ordinary window** — the
  refusal carries the numbers, so copy them into the report rather than raising
  the constant blind.

## 11. What this check still cannot prove

* **That the fence never returns a frame from before the action.** It is proved at
  the seam and the timing is the machine's; what a live run can show is the
  opposite failure — a check that says `effect: unknown` because no frame arrived
  in time. The fence now compares the frame's `SCStreamFrameInfoDisplayTime` with
  a `mach_absolute_time()` read at the dispatch — the same base, no conversion —
  so what remains unproven is only whether the window server's display times are
  monotonic across a display change.
* **That a frame the reader panicked on is recovered from.** The callback catches
  its own unwind and records the fault, and the next look answers it; nothing here
  can make a real frame panic.
* **What a routed post would do instead.** `cargo run --example
  routed_input_probe -- <pid> click <x> <y>` posts ONE event to one process
  through `CGEventPostToPid`. It is the owner's study (M42 §7.3), not a step of
  this check, and it posts real input.
* **Anything about a window on another display, or a display this machine does
  not have.** A window dragged between two panels of different backing scales is
  its own row.

---

# Live check — controls by action, batched reads, an honest handshake (M86 P1)

> Predates protocol 13: the versions below are the ones it ran against; `cx.py`
> now says hello at 13, and a protocol 13 helper answers 13.

**What this is for.** P1 moved the accessibility walk above the platform seam
(`tree.rs`) and rebuilt the macOS reader under it. The walk's rules — its budgets,
which nodes it lists, its pages and its paths — are proved without a screen
against scripted trees (379 Rust tests). What no unit test can tell you is how
many messages a REAL application costs now, whether the new listing rule finds
controls the old one missed without losing any, and whether Chrome's accessibility
switch is now recorded and given back. This section measures those on the fixture
app and on Chrome, with the build before P1 and the build after it.

Expected outcome in one line: the same handshake on the Mac, fewer messages per
listed control, at least as many controls listed, and Chrome's switch reported as
activated and turned off again when the helper exits.

> **Step 5 POSTS REAL INPUT** (a `set_value`). **Step 4 changes Chrome's
> accessibility mode** while the helper runs (it is turned off again when the
> helper exits). Steps 1 to 3 read only. Nothing here may be run by an agent. Run
> it yourself, at the machine, with nothing confidential on screen.

## 0. Preconditions

* **Two builds**, so every number below has a before and an after:

  ```sh
  cd /Users/sujshe/projects/compux
  git switch main && (cd native/compux && cargo build --release) \
    && cp native/compux/target/release/compux /tmp/compux-before
  git switch feat/m86 && (cd native/compux && cargo build --release) \
    && cp native/compux/target/release/compux /tmp/compux-after
  ```

  Both speak protocol 11: P1 adds a reply field and changes no shape.
* **The fixture app** (`scripts/build_fixture_app.sh`) and **Chrome** with an
  ordinary page open — a page with a form and a few links is best.
* `cx.py` from the slice-2 section, and this timer, which takes eleven listings in
  ONE helper and prints the median of the last ten beside what the last one said:

  ```sh
  cat > /tmp/cxlist.py <<'PYEOF'
  import json, os, statistics, subprocess, sys, time

  side = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          env=os.environ.copy(), text=True, bufsize=1)

  def ask(frame):
      side.stdin.write(json.dumps(frame) + "\n")
      side.stdin.flush()
      return json.loads(side.stdout.readline())

  hello = ask({"type": "request", "request_id": "r0", "action": "hello",
               "protocol_version": 11, "deadline_ms": 10000})
  envelope = {"type": "request", "deadline_ms": 30000, "session_generation": 1,
              "authorization_generation": 1,
              "sidecar_generation": hello["sidecar_generation"]}

  took = []
  for n in range(1, 12):
      started = time.monotonic()
      reply = ask({**envelope, "request_id": "r%d" % n, "action": "elements"})
      took.append((time.monotonic() - started) * 1000)

  listed = len(reply.get("elements", []))
  sent = reply.get("ax_messages")
  print(json.dumps({
      "listed": listed,
      "ax_messages": sent,
      "per_listed": round(sent / listed, 1) if sent and listed else None,
      "p50_ms": round(statistics.median(took[1:])),
      "truncated": reply.get("truncated"),
      "ax_activation": reply.get("ax_activation"),
  }))
  side.stdin.close()
  side.wait()
  PYEOF
  ```

  The before build prints `"ax_messages": null`: it does not count.

## 1. The handshake is unchanged on the Mac (10 seconds, fails fastest)

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py /tmp/compux-after </dev/null | head -1
```

`actions` lists the same nineteen verbs as before, in the same order, and
`capabilities.input_methods` is `["foreground_hid", "ax"]`. On the Linux build the
same handshake lists neither `ax` nor `inspect`, `elements`, `press`, `set_value`,
`select_target` and `release_target`; that is proved by a test on each platform,
and is worth one look on the Pop!_OS desktop only if you are already there
(`hello` reads nothing from the screen).

## 2. Messages per listed control (M1, M2, M3, M7)

Bring the fixture window to the front, then:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cxlist.py /tmp/compux-before
COMPUX_DISCLAIMED=1 python3 /tmp/cxlist.py /tmp/compux-after
```

* **`per_listed` on the after build should be about 5.5 or less on the fixture
  window.** The reader before P1 spent ten or eleven messages on every control it
  listed — role, title, description when there was no title, position, size,
  subrole, value, enabled, action names, settable and the children array — before
  counting a single node it passed over, so about 5.5 is M1's "at most half". The
  after build spends one batched read, the action names, whether the value may be
  written, the value (not for a secure field), the child count and a page of
  children only when there are some: four to six. A higher figure is nodes passed
  over (three or four messages each, before and after alike); paste the reply
  rather than judging it.
* **What `ax_messages` counts:** the messages of the ONE walk whose list the reply
  returns. It leaves out the activation's own reads and writes, any `inspect`, and
  the earlier walks of an empty-tree poll (step 4), so `per_listed` divides one
  walk's cost by that walk's controls even on Chrome's first listing.
* **`p50_ms` should be no worse after than before.** Write both down.
* `truncated` should be absent on the fixture window on both builds.

Then bring Chrome to the front and run both again. Chrome's figure is dominated by
the web nodes the walk passes over, so record it rather than judging it against
5.5; `truncated: "time"` or `"nodes"` there is worth writing down too.

## 3. Controls listed, before and after (M4)

From the same runs, compare `listed` for each application.

* **The after build lists at least as many controls as the before build, and
  usually more.** The new ones are nodes whose role is not one of the fixed fourteen
  (an `AXGroup`, an `AXRow`, an `AXImage`) but whose own action list advertises
  `AXPress`, `AXConfirm`, `AXPick`, `AXIncrement`, `AXDecrement` or `AXOpen`.
  Expect `AXScrollBar` among them: a scroll bar advertises `AXIncrement` and
  `AXDecrement`, so every scroll area adds up to two (vertical and horizontal).
  To see which, run `{"action":"elements"}` through `cx.py` on each build and diff
  the roles.
* **Fewer on the after build is a regression.** With `truncated: "time"` it is a
  slow application: a node that did not answer within 250 ms is skipped and the
  listing says so. With no `truncated`, the likeliest cause is a node whose
  batched read failed outright — it is not listed, though what is inside it still
  is. Paste both listings, and note which controls are missing.

## 4. Chrome's accessibility switch is recorded and given back (M5)

Quit Chrome completely and start it again, so its accessibility mode starts off.
Open the same page, bring it to the front, and run the after build once:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py /tmp/compux-after '{"action":"elements"}' </dev/null
```

* If the first walk found no controls, `ax_activation` names the switch that
  worked — `AXManualAccessibility activated` or `AXEnhancedUserInterface
  activated` — and how long the tree took to appear (up to 2400 ms now, to outlast
  Chromium's two-second debounce). The before build said `activation refused:
  AXError -25208` for the same Chrome, because Chrome applies
  `AXEnhancedUserInterface` and answers "not implemented" anyway; the after build
  reads the attribute back and believes that instead.
* If the first walk already found controls, nothing was switched (the switch is
  tried only on an empty tree) and this step proves nothing: quit Chrome and try
  again with a fresh launch.
* **It is turned off again when the helper exits.** With Xcode's Accessibility
  Inspector pointed at Chrome's application element, `AXEnhancedUserInterface`
  (or `AXManualAccessibility`) reads true while the helper runs — keep `cx.py`
  open by leaving off `</dev/null` — and false a moment after you press ctrl-D.
* **A switch that was already on is left on.** Turn VoiceOver on (cmd-F5), quit
  and relaunch Chrome, and repeat the run. If the first walk is empty,
  `ax_activation` now says `AXEnhancedUserInterface already on, left as it was`
  (or the same for `AXManualAccessibility`), and after ctrl-D the Inspector still
  reads it true: the helper never turns off a switch VoiceOver turned on. Turn
  VoiceOver off again afterwards.

## 5. A field that shows its value late now verifies (M6)

**This step POSTS REAL INPUT.** In the fixture app, set its text field by
reference through the after build:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py /tmp/compux-after
{"action":"elements"}
{"action":"set_value","observation_id":"<the id it printed>","element_ref":"<the text field>","value":"grace"}
```

`verified` is `true` and `receipt.effect` is `"verified"`, as before. On a field that
formats or commits late — a number or date field, or a form field in Chrome — the
before build often said `verified: false` with the right text arriving a moment
later; the after build reads it back every 50 ms for up to 400 ms, and
`receipt.timings_ms.settle` says how long it waited.

## 6. The numbers

| Application | Build | `listed` | `ax_messages` | `per_listed` | `p50_ms` | `truncated` |
|---|---|---|---|---|---|---|
| FixtureApp | before | | n/a | n/a | | |
| FixtureApp | after | | | | | |
| Chrome | before | | n/a | n/a | | |
| Chrome | after | | | | | |

## 7. What this check still cannot prove

* **That every application answers a batched read.** The reader asks for seven
  attributes in one `AXUIElementCopyMultipleAttributeValues`. A node whose
  application fails that call outright is not listed (its children still are).
  Step 3's comparison is what would show it.
* **That the 250 ms read timeout is long enough everywhere.** A slow application
  now costs a quarter of a second per message, not a second; a node that needs
  longer is skipped rather than waited on, and the listing says `truncated:
  "time"`. A slow application that lists fewer controls with that note is this.
* **The Linux reader.** Nothing here touches Linux accessibility; P1 only makes the
  Linux build stop offering it.

# Live check — controls before pixels: scopes, verbs, waits, surfaces (M86 P2)

> Predates protocol 13: the versions below are the ones it ran against; `cx.py`
> now says hello at 13, and a protocol 13 helper answers 13.

**What this is for.** Protocol 12 adds scoped listings, finds, skeletons and
drills, seven verbs on a reference that act through the accessibility API
alone, waits on the tree, and the surfaces a receipt names. The unit tests
script every rule against a recording platform on Linux, and the macOS reader
behind them compiles and lints but has never run. This section runs each new
thing once on a real Mac, against the fixture app, plus one web page for a slow
control. It also measures what the new per-control reads cost.

Expected outcome in one line: every scope lists what it names, every verb changes
the control and reads it back (or says it already held), a wait answers `met`
when the control arrives and `not_met` when it does not, and a sheet the action
opened rides the receipt.

> **Steps 3, 4 and 5 POST REAL INPUT**: accessibility writes and presses on the
> fixture app, and one key press. Steps 1, 2 and 6 read only. Nothing here may be
> run by an agent. Run it yourself, at the machine, with nothing confidential on
> screen.

## 0. Preconditions

* **Two builds**, P1 (protocol 11) for the message counts in step 6 and P2:

  ```sh
  cd /Users/sujshe/projects/compux
  git switch <the P1 commit> && (cd native/compux && cargo build --release) \
    && cp native/compux/target/release/compux /tmp/compux-p1
  git switch feat/m86 && (cd native/compux && cargo build --release) \
    && cp native/compux/target/release/compux /tmp/compux-p2
  ```

* **The fixture app** (`scripts/build_fixture_app.sh`), in front, its window
  showing the AppKit and SwiftUI controls.
* `cx.py` from the slice-2 section, with `"protocol_version": 12` in its `hello`
  for the P2 build. Every request below goes through it, one line at a time:

  ```sh
  COMPUX_DISCLAIMED=1 python3 /tmp/cx.py /tmp/compux-p2
  ```

## 1. The handshake (10 seconds, fails fastest)

`protocol_version` is `12`. `actions` lists twenty-six verbs: the nineteen of
protocol 11 with `focus`, `select`, `toggle`, `expand`, `collapse`, `scroll_to`
and `wait_for` after `set_value`. The Linux build lists them all but `inspect`
and the bound windows' two (the M86 L1 section). A test proves that on each
platform.

## 2. Every scope once, a find, a skeleton and a drill (read only)

```json
{"action":"elements","scope":"window"}
{"action":"elements","scope":"app"}
{"action":"elements","scope":"focused"}
{"action":"elements","query":{"role":"checkbox"}}
{"action":"elements","query":{"name":"save"}}
{"action":"elements","scope":"window","skeleton":true}
{"action":"elements","root":"<a cut node's element_ref>","observation_id":"<the skeleton's id>"}
```

* Every entry has a normalised `role` (`button`, `checkbox`, `textfield`, …)
  beside its `native_role`, and `verbs` in place of `actions` and `settable`.
  The AppKit checkbox reads `checked`, and a secure field has `"secure": true`
  and no `value`.
* `window` is the fixture window's controls only, and the reply says
  `"scope":"window"`. `app` adds the menu bar's. `focused` lists the focused
  control first: click into the text field before you send it.
* The find by role lists both checkboxes (AppKit and the SwiftUI toggle), and
  nothing else. The find by name lists both Save buttons (Document, Sidebar)
  with their `path`s.
* The skeleton says `"skeleton":{"depth":3,"hidden":N}`. Some entries carry
  `hidden`: those are the cuts. Drilling into one lists its contents numbered
  after the skeleton's last reference, and `root` echoes the reference. A
  reference from the skeleton outside that cut still presses with the drill's
  `observation_id`. The same drill with `"skeleton":true` cuts again three levels
  below its root, and with `"query":{"role":"button"}` lists only the buttons
  inside it.
* A scoped listing never asks an application to expose its tree. Quit and
  reopen a Chromium-based browser, send `{"action":"elements","scope":"window"}`
  with it in view first: note whether it lists anything and whether the reply
  has an `ax_activation` (it must not). Then send `{"action":"elements"}`, which
  may name the switch it turned on, and the scoped request again: it now lists
  the browser's controls.
* Open the sheet by hand (**Clear All…**), then send
  `{"action":"elements","scope":"dialog"}`: it lists OK and Cancel, and nothing
  else. Press Cancel by hand. The same request now answers `scope_not_found`.
* Right-click the fixture window's context-menu area, and send
  `{"action":"elements","scope":"menu"}` while the menu is open (keep `cx.py`
  in a second terminal and paste quickly). It lists the menu's items. Press
  Escape.

## 3. Each verb once (POSTS INPUT)

With a fresh `{"action":"elements","scope":"window"}` listing, and its id as
`O`:

```json
{"action":"toggle","observation_id":"O","element_ref":"<AppKit checkbox>","on":true,"check":"semantic"}
{"action":"toggle","observation_id":"O","element_ref":"<AppKit checkbox>","on":true}
{"action":"focus","observation_id":"O","element_ref":"<AppKit text field>"}
{"action":"type","observation_id":"O","element_ref":"<AppKit text field>","text":"ada"}
{"action":"type","observation_id":"O","element_ref":"<AppKit secure field>","text":"x"}
{"action":"select","observation_id":"O","element_ref":"<a row of the AppKit list>"}
{"action":"scroll_to","observation_id":"O","element_ref":"<the far list's bottom row>"}
```

* The first toggle: `receipt.effect` is `"changed"`, `state_before` is `"off"`,
  `state_after` is `"on"`, and `element_after` says `"checked": true`. The box is
  ticked on screen, and the pointer never moved.
* The second toggle: `dispatch` is `"not_sent"`, `already` is `true`, and the box
  is untouched.
* `focus`: the caret is in the field and `state_after` is `"focused"`. Now bring
  another app's window to the front and repeat it. The answer is `focus_refused`,
  and the fixture window stays where it is: **focus never activates a window**.
* `type` into the field: no key events (watch the keyboard viewer if you have
  it). The field shows `ada` at the caret, the reply's `value` says what it
  holds, and `effect` is `"changed"`. Into the secure field: the dots appear,
  `effect` is `"unknown"`, and there is no `value`.
* `select`: the row is highlighted, and `state_after` is `"selected"`.
* `scroll_to`: the far list scrolls its bottom row into view, and `effect` is
  `"changed"`. Again, now that it is in view: `"not_observed"`.
* A verb with no route is refused: `{"action":"toggle", … the AppKit button …,
  "on":true}` answers `ax_action_unsupported`, and nothing is pressed.
* The fixture has no disclosure or outline row. Run `expand` and `collapse` once
  on any outline in Finder's sidebar (a "Locations" or "Tags" header):
  `state_before` and `state_after` name `expanded` and `collapsed`.

## 4. A sheet rides the receipt (POSTS INPUT)

```json
{"action":"press","observation_id":"O","element_ref":"<Clear All…>"}
```

`receipt.surfaces` is
`[{"kind":"dialog","native_kind":"AXSheet","label":"Clear all fields?"}]` (the
label as the sheet gives it). Press Cancel by hand. A press with nothing opened
answers `"surfaces":[]`, and a refused request (`element_ref` `e999`) carries no
`surfaces` at all.

Then the same in one request, waiting on the tree:

```json
{"action":"press","observation_id":"O","element_ref":"<Clear All…>","check":{"kind":"semantic","until":{"kind":"appears","role":"dialog"}}}
```

`receipt.check` is `{"kind":"semantic","until":"met","looks":N,"waited_ms":M}`
with a small `N`. Leave the sheet open, and send the same request again: the
condition held before the input, so it says `"held_before"` (and the press is
answered by a modal window: note what `dispatch` says). Press Cancel by hand.

## 4a. A bound window's scopes (POSTS INPUT)

The unit tests prove what a binding does to `focused`, `menu` and `dialog` on a
recording platform; the macOS reader's half (an element's `AXWindow` against the
bound window, for the focus and for a menu of the application's) has never run. Bind the fixture window (`windows`, then
`select_target` with its id and `"mode":"visual"`, `T` below), and send each with `"target_id":"T"`:

* With the caret in the fixture's text field,
  `{"action":"elements","scope":"focused","target_id":"T"}` lists the field.
* Open the sheet by hand (**Clear All…**): `{"action":"elements","scope":"dialog","target_id":"T"}`
  lists OK and Cancel; a press with `"target_id":"T"` on Clear All… names the sheet
  in `receipt.surfaces`, once (note it if it is listed twice). With the sheet still
  open, send
  `{"action":"elements","scope":"focused","target_id":"T"}`: a control in the sheet
  is inside the bound window, so if the sheet holds the focus this lists it. Note
  what it answers: a `scope_not_found` saying focus is in another window means the
  sheet's controls name the sheet, not the window, as their `AXWindow`. Press
  Cancel by hand. The scope then answers
  `scope_not_found` saying no dialog **of the bound window** is open.
* Press the fixture's **AppKit pop-up button** through the binding (its
  `element_ref` from a listing taken with `"target_id":"T"`, pressed with
  `"target_id":"T"`), and with its menu (First, Second, Third) open send
  `{"action":"elements","scope":"menu","target_id":"T"}`,
  `{"action":"elements","scope":"window","target_id":"T"}` and
  `{"action":"wait_for","until":{"kind":"menu_open"},"timeout_ms":1000,"target_id":"T"}`.
  If macOS names the bound window as the open menu's `AXWindow`, the menu scope
  lists First, Second and Third, the wait is met (`"met":true`), and the press's
  `receipt.surfaces` names the menu; pressing Second by the menu scope's
  `element_ref` with `"target_id":"T"` picks it. If it does not, the menu scope is
  `scope_not_found` saying to release the target, and the wait is not met
  (`"met":false`). A third answer is neither: if reading the menu's `AXWindow`
  does not answer within 250 ms, the scan stops, the menu scope is
  `scope_not_found` saying the look stopped before it finished, and the wait is
  not met with `"truncated":"time"`. Note which answer came (with `truncated` if
  the not-met reply carries it, so a slow read is not recorded as macOS not naming
  the window), and whether the window scope lists the items (AppKit listing the
  open menu under the pop-up button): together they say whether "press a pop-up,
  pick an item" works under a binding. Press Escape.
* Right-click the context-menu area and send
  `{"action":"elements","scope":"menu","target_id":"T"}` while it is open. Like the
  pop-up's menu, it lists the menu's items if macOS names the bound window as the
  menu's `AXWindow`, and otherwise answers `scope_not_found` saying to release the
  target; note which. The same request without `target_id` lists the menu's items
  either way. Press Escape.
* TextEdit with two documents open: bind the first, click into the second, and
  send `{"action":"elements","scope":"focused","target_id":"T"}`: `scope_not_found`
  saying focus is in another window of the application. Nothing of the second
  document is listed. Then, still bound to the first, right-click in the second
  and, with its menu open, send
  `{"action":"elements","scope":"menu","target_id":"T"}` and
  `{"action":"wait_for","until":{"kind":"menu_open"},"timeout_ms":1000,"target_id":"T"}`:
  `scope_not_found` saying to release the target, and `"met":false`. If the
  menu's items are listed, macOS names the wrong window as a menu's `AXWindow`,
  and the `AXWindow` mark must be dropped: report it. Press Escape.
* `{"action":"screenshot","target_id":"T","marks":true}` badges the fixture
  window's controls; press one by its mark's `element_ref` with `"target_id":"T"`
  and it acts. With the context menu open over the window, the same screenshot
  badges the menu's items exactly when the step above listed them under the
  binding, and none of them otherwise. A window
  bound without an accessibility element (`ax_binding` not `bound`) gets marks
  with points and no `element_ref`.
* With the fixture bound again, a reference from step 2's listing (taken without
  `target_id`) pressed with `"target_id":"T"` is `stale_element`, saying it was
  listed without a window binding, and **nothing is pressed** (watch the control);
  the same control from a listing taken with `"target_id":"T"` presses.

## 5. Waiting on a slow control (POSTS INPUT)

Open this page in Chrome. Its button turns enabled two seconds after it loads.

```
data:text/html,<button id=b disabled onclick="document.title='done'">Go</button><script>setTimeout(()=>b.disabled=false,2000)</script>
```

Reload, list it at once, and wait:

```json
{"action":"elements"}
{"action":"wait_for","observation_id":"<that id>","until":{"kind":"enabled","element_ref":"<Go>"}}
```

`met` is `true` and `waited_ms` is between about 1000 and 2000. Reload and wait
again with `"timeout_ms":500`: `met` is `false`, `looks` is 6, and there is no
`deadline_cut`. Reload once more and send the wait with `"deadline_ms":1000`
and `"timeout_ms":5000` beside it: `met` is `false` and `"deadline_cut": true`,
because the request's own deadline ended it.

Then press it and wait on the title in the same request:

```json
{"action":"press","observation_id":"<id>","element_ref":"<Go>","check":{"kind":"semantic","until":{"kind":"window_title","contains":"done"}}}
```

`until` is `"met"`.

## 6. What the new reads cost

With the fixture window in front, run `/tmp/cxlist.py` from the P1 section
against both builds (with `"protocol_version": 12` for the P2 one):

* **`per_listed` rises by about six to eight on P2.** Each listed control now
  also costs its write routes (one `AXUIElementIsAttributeSettable` per route,
  which has no batched form: five, or six for a control with no `AXExpanded` to
  write), its states (one batched read), and, under a container that selects its
  children, one question to that container per parent. Reading a value asks for
  the role and subrole first (two messages) on both builds, since the secure-field
  fix. Write both figures down. More than ten above P1 is worth pasting.
* `p50_ms` should stay below a second on the fixture window.

| Build | `listed` | `ax_messages` | `per_listed` | `p50_ms` |
|---|---|---|---|---|
| P1 | | | | |
| P2 | | | | |

## 7. What this check still cannot prove

* **Every application's routes.** `AXSelectedText`, `AXSelectedChildren`,
  `AXDisclosing` and `AXFocused` are settable where the application says so. An
  application that says so and ignores the write reads back unchanged:
  `not_observed`, never `changed`.
* **Menus inside web content and custom popovers.** The surface scan reads the
  application's windows, their children and the menu bar, at most 64 nodes. A
  dialog drawn inside a web page is not a surface.
* **Linux.** Nothing here touches Linux accessibility: the M86 L1 section below
  runs the same verbs through AT-SPI.

# Live check — controls on Linux through AT-SPI (M86 L1)

> Predates protocol 13: the versions below are the ones it ran against; `cx.py`
> now says hello at 13, and a protocol 13 helper answers 13.

**What this is for.** The Linux build now lists controls with normalised roles
and verbs, acts on them through AT-SPI (`press`, `set_value`, `type` by
reference, `select`, `toggle`, `expand`, `collapse`, `focus`, `scroll_to`), waits
on the tree, and names the menus and dialogs an action opened. Every rule is
tested against fake AT-SPI servers, and every verb has run against the GTK 3,
GTK 4 and Qt fixture apps in private containers (`fixtures/linux/spike/spike.sh`,
stages `verbs` and `verbs-jammy`), judged by what each fixture recorded. None of
it has run on a real GNOME desktop. This section runs it once on yours: Pop!_OS
22.04, GNOME 42, an X11 session, at-spi2-core 2.44 and the ATK bridge 2.38 that
aborts an application asked `Action.GetActions`.

Expected outcome in one line: the fixture apps survive every listing and every
verb, each verb changes its control and the fixture records it, and the probe
names the X11 session by its socket.

> **Steps 3, 4 and 5 POST REAL INPUT** through the accessibility bus to the
> fixture apps: presses, text, selections, a menu and a dialog. Steps 1, 2, 2a
> and 6 read only (in 2a you click the fixture yourself). Nothing here may be run by an agent. Run it yourself, at the machine,
> with nothing confidential on screen. The fixture apps run on your desktop for
> this check only; everywhere else they run in a private container.

## 0. Preconditions

* **The build**, from the branch with L1 on it:

  ```sh
  cd ~/src/compux && git switch feat/m86
  (cd native/compux && cargo build --release)
  CX=$PWD/native/compux/target/release/compux
  ```

* **The GTK fixture apps** (`python3-gi`, `gir1.2-gtk-3.0` and `gir1.2-gtk-4.0`;
  22.04 ships GTK 4.6, and packages no PyQt6, so the Qt fixture runs in the
  containers only). Each in its own terminal, each writing what happened to its
  state file:

  ```sh
  python3 fixtures/linux/fixture_gtk3.py --state-file /tmp/gtk3.json
  python3 fixtures/linux/fixture_gtk4.py --state-file /tmp/gtk4.json
  ```

  A GTK 4 application joins the accessibility bus only if the bus was up when it
  started; on a GNOME login it always is.
* `cx.py` from the slice-2 section, with `"protocol_version": 12` in its `hello`.
  Every request below names its listing's `observation_id` (the `O` of the
  `elements` line before it), so the script's own `ADDRESSED` list does not
  matter. Keep one session for a whole step:

  ```sh
  python3 /tmp/cx.py "$CX"
  ```

* To read what a fixture recorded: `python3 -m json.tool /tmp/gtk3.json | tail -20`.

## 1. The handshake and the probe (10 seconds, fails fastest)

```json
{"action":"probe"}
```

`hello` says `"protocol_version": 12`, `capabilities.input_methods` is
`["foreground_hid","ax"]`, and `actions` lists twenty-three verbs: every one the
Mac lists but `inspect`, `select_target` and `release_target`. The probe says
`"display_server": "x11"`, `"x11_endpoint": true`, and capture and input `true`.
It also says what a doctor shows of accessibility, read only (no event
registered, no application read, nothing set):

- `accessibility_bus.state` is `"answering"`, `applications` about as many as
  the accessible applications you have open, and `status` is read (both `false`
  unless a screen reader or another assistive technology runs);
- `accessibility_packages` is `{"source": "dpkg", "at_spi2_core": "2.44.0-3",
  "atk_bridge": "2.38.0-3"}`, the versions `dpkg -l at-spi2-core
  libatk-bridge2.0-0` prints;
- `toolkit_notes` has a `qt` note while `status` reads both `false`, and a
  `chromium` note always.

Then `{"action":"inspect","x":1,"y":1,"observation_id":"x"}` answers
`unknown_action`.

Now the helper with no display of its own, as a daemon started before login has
it (read only: it reads two names from the user manager, sets nothing):

```sh
env -u DISPLAY -u WAYLAND_DISPLAY -u XAUTHORITY python3 /tmp/cx.py "$CX" '{"action":"probe"}' </dev/null
```

Its stderr says `took ["DISPLAY", "XAUTHORITY"] from the user manager` (the
names only, never a value). The probe says `x11` again, `"display_adopted":
true`, and since M86 L2 capture and input `true`: the helper reaches the adopted
display with its authority as its own (the M86 L2 section checks its pixels).
`systemctl --user show-environment | grep -c DISPLAY` should be at least 1 for
this to hold; if it is 0, GNOME did not import the display into the user
manager, and the probe answers `none`: write that down.

## 2. The GTK 3 fixture survives a listing (read only)

With **Compux Fixture GTK3** in front:

```json
{"action":"elements"}
{"action":"elements","scope":"window"}
{"action":"elements","query":{"name":"save"}}
```

* The fixture is still running after each (its terminal shows no `SIGABRT`, and
  `pgrep -f fixture_gtk3` still answers): the ATK bridge 2.38 aborts an
  application asked `GetActions`, and compux never asks it.
* Roles are normalised (`button`, `checkbox`, `textfield`, `slider`, `row`,
  `cell`, `tab`) beside the AT-SPI `native_role` (`push button`, `check box`, …),
  and every control has `bounds` and a click point.
* The Fruit and History rows are named by their labels (`Apple`, `Entry 1`), the
  pop-up button is named `GTK3 pop-up button` and lists none of its items, and no
  History row below the list's visible end is listed.
* The find lists both Save buttons with their `path`s (Document, Sidebar).
* `verbs`: the button `press`; the checkbox `press`, `toggle` and `focus`; the
  text field `set_value`, `type` and `focus`; the Folders cells `expand` and
  `collapse`; the Fruit rows and the tabs `select`.

## 2a. A removed GTK 3 row, read within 16 s (read only; one click by you)

compux finds a reference by an object's own account of its place (its `Parent`
and `GetIndexInParent`) on Qt only. A destroyed GTK 3 object was measured
elsewhere to keep answering its old parent and index for about 16 s, and taking
its word would bind a row the list no longer has. This step reads what a row of
the GTK 3 fixture says right after its list drops it. The script reads the
fixture's objects only (it refuses any other process), never sends
`GetActions` or `GetAll`, and acts on nothing: the collapse is your click.

With **Compux Fixture GTK3** running and Projects expanded in its Folders list
(it starts expanded):

```sh
python3 fixtures/linux/removed_row.py --pid "$(pgrep -f 'fixture_gtk3.py --state-file /tmp/gtk3.json')"
```

It prints the row `Alpha` with `listed_there=yes`, then asks you to collapse
Projects: **click Projects' triangle in the fixture window**, then press Enter in
the terminal at once. For 20 s it prints, once a second, what the removed row
says: its `parent`, `index`, whether that parent still lists it there, and its
`states`.

* In the containers (bridge 2.38 and 2.52) the removed row answered
  `UnknownObject` to every read from the first second.
* Write down what yours says, and when it changes. A row that answers its old
  `parent` and an `index` with `listed_there=no` is the case the Qt-only rule
  is for: compux calls it `stale_element`, never the row it was.

Then expand Projects again by its triangle: step 3 collapses it.

## 3. Each verb once, on GTK 3 (POSTS INPUT)

Take a fresh `{"action":"elements","scope":"window"}` and use its id as `O` and
its references below. After each, read `/tmp/gtk3.json`.

* **`{"action":"press","observation_id":"O","element_ref":"<GTK3 button>"}`**: the
  fixture records `gtk3.button press`, and the pointer never moved.
* **`{"action":"toggle","observation_id":"O","element_ref":"<GTK3 checkbox>","on":true}`**:
  `effect` `changed`, `state_before` `off`, `state_after` `on`; the fixture records
  `toggle on`. **Send it again**: `dispatch` `not_sent`, `already` `true`.
* **`{"action":"set_value","observation_id":"O","element_ref":"<GTK3 text field>","value":"hello"}`**:
  `effect` `verified`; the fixture records `set_value hello`.
* **`{"action":"type","observation_id":"O","element_ref":"<Search>","text":"abc"}`**:
  no key events; the field shows `abc`, the reply's `value` says so.
* **`{"action":"focus","observation_id":"O","element_ref":"<Search>"}`**: the caret
  is in the field, the fixture records `search focus`. **Bring another window to
  the front and send it again**: `focus_refused`, and the fixture window stays
  behind. Focus never activates a window.
* **`{"action":"select","observation_id":"O","element_ref":"<Banana>"}`** and
  **the same on the `Advanced` tab**: each recorded as `select`.
* **`{"action":"expand","observation_id":"O","element_ref":"<Documents>"}`** and
  **`collapse` on `Projects`**: recorded as `expand Documents`, `collapse Projects`.
* **`{"action":"set_value","observation_id":"O","element_ref":"<Volume>","value":"75"}`**:
  recorded as `set_value 75`.
* **`{"action":"scroll_to","observation_id":"O","element_ref":"<the last History row listed>"}`**:
  the list scrolls that row fully into view, `effect` `changed`; again,
  `not_observed`.
* **`press` on `GTK3 disabled button`**: `element_disabled`, nothing recorded.

## 4. A menu and a dialog, on GTK 3 (POSTS INPUT)

* **`press` on `Actions`** (the menu bar's menu), then at once
  `{"action":"wait_for","until":{"kind":"menu_open"}}`: `met` `true`. Then
  `{"action":"elements","scope":"menu"}` lists `Export Report` and `Print Preview`;
  **press `Export Report`** in that listing: the fixture records
  `menu activate Export Report`.
* **`{"action":"press","observation_id":"O","element_ref":"<Clear All…>","check":{"kind":"semantic","until":{"kind":"appears","role":"button","name":"Cancel","scope":"dialog"}}}`**:
  `receipt.check.until` is `met`, and `receipt.surfaces` names the dialog (GTK 3
  makes it an `alert`, `native_kind` `alert`). `{"action":"elements","scope":"dialog"}`
  lists OK and Cancel; **press Cancel**: recorded as `dialog cancel`.

## 5. The GTK 4 fixture (POSTS INPUT)

With **Compux Fixture GTK4** in front, `{"action":"elements","scope":"window"}`:

* Every control is listed **without** `bounds`, `x` and `y` (GTK 4 answers every
  screen position at 0, 0, on X11 too), and the reply says nothing is wrong.
* The check box lists no `toggle` and the fields no `focus` (GTK 4 names no action
  on a check box and refuses `GrabFocus`). A `toggle` on it answers
  `ax_action_unsupported`, nothing sent.
* **`press` the GTK4 button, `set_value` the text field, `select` Banana and the
  Advanced tab, `expand` the `Documents` button in Folders** (the row named
  Documents selects; the button inside it expands): each recorded in
  `/tmp/gtk4.json`.
* **`scroll_to` on `Entry 200`** (GTK 4 lists every row of its list): the list
  scrolls to its end, and the fixture records `far_list scroll bottom`.
* **`press` on `Clear All…`**, then `{"action":"elements","scope":"dialog"}`. In
  the containers (Openbox) no GTK 4 window reads ACTIVE while its dialog is open,
  so this answers `scope_not_found`. Write down what GNOME does: a listing of the
  dialog means Mutter gives a dialog opened by an accessibility press the focus.
  Close the dialog by hand.
* A GTK 4 menu-bar item names no action: `press` on `Actions` answers
  `ax_action_unsupported`.

## 6. The numbers

`{"action":"elements"}` five times on each fixture, and write down
`ax_messages` and how long the reply took (the script prints each reply as it
arrives; a stopwatch is enough):

| Fixture | listed | `ax_messages` | time |
|---|---|---|---|
| GTK 3 | | | |
| GTK 4 | | | |

## 7. What this check still cannot prove

* **Qt on this desktop.** 22.04 packages no PyQt6; the Qt fixture ran in the
  containers only. There a menu-bar item opens by its `ShowMenu`, list and tree
  items are selected by their own `Toggle` (Qt lists no `Selection`; a tab is
  pressed), a tree cell has no `expand`, and there is no `scroll_to`.
* **Wayland.** Controls on a Wayland session are listed without positions and act
  by reference; nothing here runs one. Pixels on Wayland are checked in the M86 L2
  section below, part B.
* **Chromium and Electron.** `scroll_to` through `Component.ScrollTo` and the
  `toolkit_accessibility_off` refusal are tested against fakes only here.
* **An application that is not on the accessibility bus** (a Qt one without
  `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`, a GTK 4 one started before the bus) leaves
  no window reading ACTIVE there: `elements` says so and names the switches, but
  cannot name the application until the window list arrives in a later stage.

# Live check — Linux pixels on x11rb and the GNOME portal (M86 L2)

> Predates protocol 13: the versions below are the ones it ran against; `cx.py`
> now says hello at 13, and a protocol 13 helper answers 13.

**What this is for.** The Linux build no longer captures, clicks, types or pastes
through xcap, enigo and arboard. On X11 it speaks to the X server itself (x11rb):
XTEST with the server's own keymap, the core `GetImage` in strips, RandR, EWMH, and
a `CLIPBOARD` it owns. On GNOME Wayland it goes through the XDG desktop portal under
the app id `io.tezra.fermix.ComputerUse`. In private containers (Xvfb, openbox, the
GTK 3 fixture; `fixtures/linux/spike/spike.sh`, stage `pixels`) a click, typing, a
paste, a refused character and a frame against a known pattern all pass, and a
button a killed helper held is released by the next one. The portal route is
tested against a fake portal only: nothing here has met a real GNOME Shell.

Expected outcome in one line: on your X11 desktop compux's frame is GNOME's picture,
and its clicks, keys and paste land where they are aimed; on the Wayland VM one
dialog grants the session, and a restarted helper is not asked again.

> **Steps A3, A4, B1 (its `remote` runs), B3, B4, B5 and B6 POST REAL INPUT**: clicks,
> typed text and a paste, into the GTK 3 fixture (A) or Text Editor (B). The other steps read only. Nothing
> here may be run by an agent. Run it yourself, at the machine, with nothing
> confidential on screen.

## A. Your X11 desktop (Pop!_OS 22.04, GNOME 42)

### A0. Preconditions

* The build, from the branch with L2 on it, and `cx.py` from the slice-2 section
  with `"protocol_version": 12` in its `hello`:

  ```sh
  cd ~/src/compux && git switch feat/m86
  (cd native/compux && cargo build --release)
  CX=$PWD/native/compux/target/release/compux
  ```

* The GTK 3 fixture in its own terminal: `python3 fixtures/linux/fixture_gtk3.py
  --state-file /tmp/gtk3.json`. To read what it recorded: `python3 -m json.tool
  /tmp/gtk3.json | tail -20`.

### A1. Is the frame honest? (read only, fails fastest)

Whether a grab of the root window shows what GNOME's GPU compositor draws, on the
code that ships. Put something GPU-drawn in view (a playing video in Firefox, or
`glxgears`), then:

```sh
python3 fixtures/linux/spike/owner/owner_capture.py --binary "$CX" --out ~/l2-frame
gnome-screenshot -f ~/l2-frame/gnome.png       # straight after, same scene
```

* `~/l2-frame/compux.png` and `~/l2-frame/gnome.png` show the same scene: the video
  or GL window and the top bar drawn in both, not black or stale in compux's. If
  they are not, stop here: the X11 frame needs Composite capture, which is a later
  stage's, and nothing below changes that.
* `~/l2-frame/compux.json`'s `physical` size is your monitor's size in pixels, as
  `xrandr | grep '*'` prints it: compux now works in root pixels at a scale of 1,
  whatever GNOME's text scaling says.

### A2. The handshake and the probe (read only)

```sh
python3 /tmp/cx.py "$CX" '{"action":"probe"}' </dev/null
```

* `hello` lists `screenshot`, the clicks, `mouse_move`, `left_click_drag`, `scroll`,
  `key`, `wait_for_change`, `paste` and `windows`, and `input_methods` is
  `["foreground_hid","ax"]`.
* The probe says `"x11_pixels": {"xtest": true, "keymap": true}` and `"portal":
  {"running": …, "version": "1.14.4-…", "registry": …, "screenshot_permission": …}`:
  22.04's portal has no Registry. The probe starts neither the portal nor its store,
  so either may read not running (`"running": false`, `"registry": null`,
  `"screenshot_permission": "not_running"`). Write down what it shows.

Then the helper with no display of its own (read only):

```sh
env -u DISPLAY -u WAYLAND_DISPLAY -u XAUTHORITY python3 /tmp/cx.py "$CX" \
  '{"action":"probe"}' '{"action":"screenshot"}' </dev/null
```

Its stderr names what it took from the user manager (expect `DISPLAY` and
`XAUTHORITY`); the probe says `"display_adopted": true` and capture and input
`true`; the screenshot answers `ok` with the same size as A1's. If it is refused,
write down the refusal and whether `systemctl --user show-environment | grep -c
XAUTHORITY` is 0.

### A3. Clicks, keys and a paste into the GTK 3 fixture (POSTS INPUT)

Copy some text of your own first (select a word anywhere, Ctrl+C): the paste puts it
back afterwards. With **Compux Fixture GTK3** in front, one `cx.py` session
(`python3 /tmp/cx.py "$CX"`, then one line at a time):

* **`{"action":"left_click","element_ref":"<GTK3 button>"}`** (take the reference
  from a `{"action":"elements","scope":"window"}` line): the pointer moves to the
  button and clicks it; the fixture records `gtk3.button press`, and the receipt's
  `input_method` is `foreground_hid`.
* **`left_click` on `GTK3 text field`, then `{"action":"type","text":"hello"}`**:
  the field shows `hello`; the fixture records `set_value hello`.
* `{"action":"type","text":"é"}` (with your layout's `é` not on a key; a US layout
  has none): `text_outside_layout`, the detail names `é` and `paste`, and nothing is
  typed.
* Turn **Caps Lock on**, then `{"action":"type","text":"abc"}`:
  `keyboard_not_neutral`, the detail says Caps Lock, nothing typed. Turn it off.
* **`{"action":"paste","text":" and ✓ pasted"}`**: the field shows `hello and ✓
  pasted`.
* End the session (Ctrl-D). In any text field, press Ctrl+V: your own text from
  before the step comes back. compux kept it on the clipboard until it exited; write
  down if it came back empty (no clipboard manager took it over at exit).

### A4. The pointer by point, and a drag (POSTS INPUT)

* **`{"action":"left_click","x":X,"y":Y}`** at the GTK3 button's centre read off the
  `image` line's picture (the script prints the screenshot it aimed through): the
  fixture records the press. This is the root-pixel scale on your display.
* **`{"action":"left_click_drag","from":{"x":A,"y":B},"to":{"x":C,"y":D}}`** on the
  GTK3 slider's knob to its far end: the slider moves; then `ls
  "$XDG_RUNTIME_DIR/compux-held"` lists nothing (the journal is gone once the button
  is up). A helper killed mid-drag was released by the next start in the
  containers; it is not repeated here.

### A5. What A cannot prove

* XTEST and `GetImage` under GNOME Shell's compositor at a scale other than 1, and
  a keyboard with a second layout group: write down your scale and layouts.
* `no_active_window` needs a desktop where no window reads ACTIVE; on GNOME one
  always does.

## B. The GNOME Wayland VM (Ubuntu 24.04, logged in for real)

### B1. The portal itself (fails fastest)

The portal alone first, with the probe script, in this order:

1. `apt policy xdg-desktop-portal`: 1.18 or later (the `Registry` compux needs).
2. The desktop file for the app id, which compux needs too:
   `~/.local/share/applications/io.tezra.fermix.ComputerUse.desktop`:

   ```
   [Desktop Entry]
   Type=Application
   Name=Fermix Computer Use
   Exec=/bin/false
   NoDisplay=true
   ```

3. `python3 fixtures/linux/spike/owner/owner_portal_probe.py screenshot` twice: a
   dialog naming **Fermix Computer Use** the first time (allow it), none the second.
   Write down the directory its `image` line names: the portal saves each
   screenshot there as a file and leaves it.
4. **`python3 fixtures/linux/spike/owner/owner_portal_probe.py remote --type-after 5
   --hold 15`**, with Text Editor focused when it says (it types `abc` and moves the
   pointer): allow the dialog, write down whether the `a` arrived, and keep the
   `restore_token` it prints.
5. **`python3 fixtures/linux/spike/owner/owner_portal_probe.py remote --token
   <that token>`** in a new process: no dialog means a restore token survives a
   restart.

If no dialog ever names the app, or the token does not survive, stop: compux's
portal route rests on both.

### B2. The handshake and the probe (read only)

Build and copy `cx.py` into the VM as in A0, then
`python3 /tmp/cx.py "$CX" '{"action":"probe"}' </dev/null`:

* `hello` lists `screenshot`, the clicks, `scroll`, `key` and `type`, and **no**
  `paste` and **no** `windows`; `input_methods` is `["foreground_hid","ax"]`.
* The probe says `"display_server": "wayland"`, `"portal": {"running": true,
  "version": "1.18.…", "registry": true, "screenshot_permission": "unset"}` (or
  `"yes"` after B1), and no dialog appears. A portal or store nobody has started
  yet reads `"running": false` or `"not_running"`: the probe does not start them. `rm -f ~/.local/state/compux/portal.json` before B3, so B3
  starts with no restore token.

### B3. The first session (POSTS INPUT)

Open Text Editor, then in one `cx.py` session:

* `{"action":"screenshot"}`: GNOME asks to share the screen and allow remote
  control, naming **Fermix Computer Use**. Pick the monitor and allow. Then the
  screenshot itself: no second dialog if B1 already allowed screenshots. Note the
  image's `width` and `height` beside the monitor's size.
* **`left_click` on Text Editor's page, then `{"action":"type","text":"abc"}`**:
  `abc` arrives, all three (the session's first key is not dropped).
* `{"action":"type","text":"é"}`: write down whether it arrives. The compositor
  drops a character its layout cannot type without saying so, so compux does not
  refuse it on Wayland.
* `cat ~/.local/state/compux/portal.json` holds a `restore_token`, and `ls -l`
  shows it `-rw-------`.
* `ls` the directory B1 step 3 wrote down: none of compux's screenshots stays
  there (compux removes each file once it has decoded).
* `{"action":"wait_for_change","timeout_ms":3000}` with nothing changing on screen
  (read only): it looks once per poll, and each look is a portal screenshot. Write
  down whether GNOME flashes the screen, or plays the shutter sound, at each look.

### B4. A restarted helper is not asked again (POSTS INPUT)

End the session (Ctrl-D) and start a new one: **`{"action":"screenshot"}` then a
`left_click` on Text Editor**. No dialog appears, and the click lands. The state
file's token has changed (each is used once).

### B5. The person ends it, and a refusal (POSTS INPUT)

* In a session, stop the sharing from the shell's indicator (top bar). The next
  `screenshot` asks again (the dialog shows); allow it.
* `rm -f ~/.local/state/compux/portal.json`, reset the stored answer, then
  `{"action":"screenshot"}` and **Deny** the dialog: `consent_refused`, the detail
  points at `fermix doctor`. The probe now says `"screenshot_permission": "no"`,
  `"screen_capture": false` and `"input_control": true`. Reset it again; the probe
  says `"unset"` and `"screen_capture": true`. The reset (compux itself never writes
  the store):

  ```sh
  gdbus call --session --dest org.freedesktop.impl.portal.PermissionStore \
    --object-path /org/freedesktop/impl/portal/PermissionStore \
    --method org.freedesktop.impl.portal.PermissionStore.DeletePermission \
    screenshot screenshot io.tezra.fermix.ComputerUse
  ```

* Once more, and leave the dialog unanswered: at 25 s `consent_timeout`. Write down
  whether the dialog closes then.

### B6. At scale 200% (POSTS INPUT: one click)

Settings → Displays → Scale 200%. Repeat B3's screenshot and **one `left_click` on
Text Editor's page**: the image's size is the monitor's logical size times 2, and
the click lands where it was aimed.

### B7. What B cannot prove

* KDE Plasma, COSMIC and wlroots compositors: pixels are refused there by design,
  and the controls stage's verbs by reference still work; nothing here runs one.
* A desktop of more than one monitor on Wayland: the portal's screenshot is the
  whole desktop and says nothing of where the others lie, so compux refuses it
  (`capture_unavailable`). Write down what a second monitor does.
* Monitors that tile into the picked one's shape: the check is by size alone, so
  four 1280×800 monitors in a 2×2 grid at 100% give the same 2560×1600 screenshot
  as one 1280×800 monitor at 200%, and compux takes them as that one monitor (its
  clicks would then land in the wrong place). If the VM can show four monitors,
  write down what compux's screenshot and one click do there.

---

# Live check — one window bound on X11, and its badge (M86 L3)

**What this is for.** On X11 the Linux build now binds a window. It reads the
bound window through Composite, so the window is still seen while another covers
it. It refuses a click on a covered point and refuses a window that was closed,
even when a new window gets its X id. It puts a badge over the window
(`compux-indicator-x11`, a second binary beside the helper) whose Pause and Stop
reach the helper's gate. All of this passes in private containers: Xvfb, openbox
and the GTK 3 fixture (`fixtures/linux/spike/spike.sh`, stage `bound`). There, the
person's clicks on the badge are judged by the gate and by what the window under a
missed click recorded. None of it has met GNOME Shell. Mutter redirects every
window itself, so on your desktop compux reads Mutter's pixmap rather than
redirecting the window. It still sends nothing until it has asked the window and
GNOME's frame around it to repaint and seen them draw every pixel, which has only
been seen under openbox. That path, a real GPU, your monitor and the badge's look
are what this check is for.

Expected outcome in one line: the bound fixture is seen under a covering window, a
click there is refused, and twenty bindings leave no badge behind. The badge sits
on the fixture's top edge, never takes your focus, and its buttons pause and stop
the helper.

> **Steps C3 to C6 POST REAL INPUT**: clicks into the GTK 3 fixture, and your own
> clicks and typing. C1 and C2 send no input, but every step from C1 on reads
> one window and puts the badge on your screen. Nothing here may be run by an
> agent. Run it yourself, at the machine, with nothing confidential on screen.

## C0. Preconditions

* The build, from the branch with L3 on it. One `cargo build` builds the helper
  and the badge into the same directory, which is where the helper looks for it:

  ```sh
  cd ~/src/compux && git switch feat/m86
  (cd native/compux && cargo build --release)
  CX=$PWD/native/compux/target/release/compux
  ls native/compux/target/release/compux-indicator-x11      # must exist
  ```

* The GTK 3 fixture in its own terminal: `python3 fixtures/linux/fixture_gtk3.py
  --state-file /tmp/gtk3.json`. To read what it recorded: `python3 -m json.tool
  /tmp/gtk3.json | tail -20`. Text Editor open beside it, as the window you type
  into and cover the fixture with.
* `fixtures/linux/spike/owner/owner_bound.py` drives every step. `cx.py` cannot
  drive them: a badge press writes an event line, which cx.py would read as the
  next reply. The script binds the window titled exactly `--title` and reads one
  JSON action per line. It sends each action in the bound window, takes a fresh
  picture of the window before a click, prints every badge press the moment it
  arrives (`event`), and with `--save` writes every picture to that directory.
  The commands below shorten it to `B`:

  ```sh
  B="python3 fixtures/linux/spike/owner/owner_bound.py --binary $CX --title 'Compux Fixture GTK3'"
  ```

## C1. The handshake, one binding, and the badge (fails fastest; no input)

This is the first L3 step, and the one most likely to fail on GNOME: compux sends
no picture of a window until the window and GNOME's frame around it have redrawn
every pixel of it after being asked to, and under Mutter that has never been
seen.

```sh
eval "$B --save ~/l3-images"
```

* The `hello` line lists `select_target` and `release_target`, and its
  `capabilities` say `"targets": true`, `"capture_methods": ["display",
  "window"]` and **`"indicator": "present"`**. `"missing"` means the badge is not
  beside the helper, and every step below fails. Stop and check C0's `ls`.
* **What failure looks like.** The `bound` line is refused
  `capture_unavailable`, its detail starting "the window's own picture could not
  be proved" and counting the parts "not drawn within 1000 ms of asking it to
  repaint". No picture is saved and no badge appears. Run it twice more, then
  once with `--title` naming Text Editor's window. If every binding is refused
  this way, the frame is never proved on this desktop: stop here, and send us
  each detail line and how long each `bound` line took. Nothing from C2 on can
  run.
* The `bound` line says `"ok": true`, `"ax_binding": "bound"`, and a `width` and
  `height` that are the fixture window's size with its title bar. Open the saved
  picture (`saved` names it): it is the fixture window, title bar included, and
  nothing around it. Write down how long the line took to come.
* **The badge is on screen**, a dark strip 28 pixels high: a green dot,
  `Fermix`, `Fixture_gtk3.py — Compux Fixture GTK3`, then **Pause** and
  **Stop**. It sits at the fixture's left, just above its title bar. With the
  fixture maximized there is no room above it (the top bar is there), so the badge
  sits just inside the window's top edge instead. Write down where it sits, and
  whether its text is sharp at your scale. The badge draws at a scale of 1 on any
  screen, so on a HiDPI panel it is small.

Ctrl-D ends the session: the badge goes with it.

## C2. Twenty bindings, and nothing left behind (no input)

```sh
eval "$B --cycles 20"
pgrep -fc compux-indicator-x11      # after it ends: 0
```

Twenty lines of `bound True … badge up True, released True, badge gone True`, and
a last line `PASS` with no failed cycles, no badges left and resident memory
growth under 4096 kB after the fifth cycle. The badge flickers on and off twenty
times. It must not once take the focus from the window you were in.

## C3. A covered window is seen, and a click on it is refused

Start a session (`eval "$B --save ~/l3-images"`). Put Text Editor over the
fixture so that none of the fixture shows, and keep Text Editor clear of the strip
above the fixture where the badge sits. Then:

* `{"action":"screenshot"}`: the saved picture is the fixture window, complete,
  with none of Text Editor in it.
* **`{"action":"left_click","x":200,"y":120}`**, a point inside the fixture and
  under Text Editor: it must be refused **`target_obstructed`**, naming Text
  Editor's window. The pointer does not move, nothing is raised, and
  `/tmp/gtk3.json` records nothing new. A click that lands anywhere is a defect: write down
  where.
* Now move Text Editor over the badge's strip as well: the badge hides. Move
  Text Editor away: the badge comes back within about a quarter of a second.
* **A menu over the fixture.** Put Text Editor beside the fixture and right-click
  in it near the edge, so its menu hangs over the fixture. Leave the menu open, take
  `{"action":"screenshot"}`, and send **`left_click`** at a point of the fixture
  the menu covers: it must be refused **`target_obstructed`**, naming the menu
  ("a menu or popup", or Text Editor's class). The menu stays open and
  `/tmp/gtk3.json` records nothing. Close the menu (Escape) and click the same
  point again: it lands. The badge must not have jumped over the open menu.
  Open the menu once more so it hangs over the badge too: the badge stays under
  it while it is open, and is back over the fixture within about a second of
  Escape.
* **GNOME's own panels over the badge.** Move the fixture so its top edge is
  just under the top bar and its left edge a little left of the clock, so the
  badge sits where the calendar drops down. Open the calendar (click the clock)
  so it hangs over the badge. The badge stays under the calendar while it is
  open, and is back over the fixture within about a second of closing it
  (Escape). Do the same with the quick settings menu, with the fixture's left
  edge under it (top right). GNOME Shell draws these in its own full-screen
  window, which takes input over the badge while they are open and is never
  unmapped, so the badge comes back only by looking again: if it stays under the
  fixture after the calendar closes, write down how long.
* If a GNOME notification is on screen over the fixture, a click at a point
  under it should be refused the same way, naming GNOME Shell. If it lands in
  the fixture instead, write it down: the shell's own windows were not seen.

## C4. The badge takes nothing from you (your own input)

With the session still bound and the badge showing:

* **Click into Text Editor and type a sentence.** Every character lands in Text
  Editor. The badge does not appear in Alt-Tab and never takes the caret.
* **Drag the fixture window** a few hundred pixels: the badge follows it within
  about a quarter of a second.
* **Click on the badge's text, away from its two buttons.** The click reaches the
  window under it (the fixture's title bar, or whatever is there), as if the badge
  were not there.

## C5. Pause, Resume and Stop reach the helper (POSTS INPUT)

In the same session, Text Editor focused:

* **Press Pause on the badge.** The session prints `event` with `operator_pause`.
  The badge's green dot becomes two orange bars, and **Pause** becomes
  **Resume**. Text Editor still has the focus: type a word and it lands there.
  **`{"action":"left_click","element_ref":"<GTK3 button>"}`** is refused
  `paused`, and the fixture records nothing. Take the reference from an
  `{"action":"elements"}` line.
* **Press Resume.** `event` with `operator_resume`; the badge is green again.
  **The same click** now lands: the fixture records the press.
* **Press Stop.** `event` with `operator_stop`, and the next click is refused
  `paused`. **Press Resume** to go on.

## C5b. Stop on the badge with the driver suspended (POSTS INPUT)

The macOS check's step 7, on X11: the badge's Stop reaches the helper's gate with
nothing else in the path. In the same session, press Resume first if C5 left it
stopped. Read two points inside the fixture's empty area from a screenshot, then
send one drag whose check waits up to 25 seconds for a dialog the fixture never
opens, so the request is still running when you press Stop:

```
{"action":"left_click_drag","from":{"x":<x1>,"y":<y1>},"to":{"x":<x2>,"y":<y2>},"check":{"kind":"semantic","until":{"kind":"appears","role":"dialog","timeout_ms":25000}}}
```

In another terminal, at once:

```sh
kill -STOP $(pgrep -f owner_bound.py)
```

* **Press Stop on the badge.**
* The left button is up: drag in Text Editor's text yourself. It selects text as
  usual, and nothing on screen is still being dragged.
* `kill -CONT $(pgrep -f owner_bound.py)`: the session prints `event` with
  `operator_stop`, and the drag's reply is `cancelled`, with a receipt that says
  the drag was sent.
* The drag itself takes about a third of a second, so by hand the Stop lands in
  the check's wait after it, not in the middle of the drag. Press **Resume** to
  go on.

## C6. Minimize, close, relaunch

Each with the window still bound, in the session:

* **Minimize the fixture**, then `{"action":"screenshot"}`: `target_minimized`,
  and the badge hides. Restore the fixture, then `{"action":"screenshot"}`: the
  picture is the fixture again.
* **Close the fixture window** (its close button), then
  `{"action":"screenshot"}`: `target_unavailable`, and the detail says the
  window was closed after it was bound. The badge hides.
* **Start the fixture again**, then `{"action":"screenshot"}` once more: still
  `target_unavailable`. The new window is another window even if it got the same
  X id, and only a new `select_target`, with `"mode":"visual"`, binds it. The
  containers prove the case of the same id given to a new window of the same
  process. GNOME cannot be made to reuse an id on demand.

## C7. What C cannot prove

* A GTK 4 window. Bind one (GNOME Settings, `--title Settings`): the binding
  should say `"ax_binding": "unavailable"`, and `elements` in it should be
  `ax_binding_unavailable`, because GTK 4 places no window on X11. Write down
  what it says.
* A title the badge's font cannot draw. Noto Sans has no CJK, so a title in
  Chinese or Japanese shows the font's missing-glyph boxes, and right-to-left text
  reads in the wrong order. If you have such a window, bind it and write down
  how the badge reads.
* A window that does not repaint when asked (a hung application) is refused
  `capture_unavailable`; the containers prove it with a window that paints only
  once. Nothing here hangs one on GNOME.
* A program clicking the badge through `SendEvent` is dropped, and the containers
  prove it; a program clicking it through XTEST cannot be told from you, on X11,
  and nothing here tries.
* A program holding a pointer grab with no window at the point takes a click
  there, and compux cannot see it.
* A new state sent to the badge while a menu is open over it (the window moved,
  or a pause) leaves it under the menu. A menu closes when you move the window,
  so the containers prove it, with a popup that stays open while the bound window
  moves and is raised.
* *Optional:* a window manager that keeps a client's own X border on its
  top-level windows (dwm, for one). Bind a window there with `--save`: the
  picture must start at the window's first pixel, with no strip of the border's
  colour along its top or left edge and none of the window cut off at its bottom
  or right. The containers prove it on a display with no window manager.

# Live check — computer history on Linux (M97 stage 4)

> Predates protocol 13: the versions below are the ones it ran against, and a
> protocol 13 helper answers 13.

**What this is for.** The Linux build now answers `observe_start`. It records the
active application on its list through the accessibility bus: its windows, the
focused control, and the settled text of the field you type in. A password field is
never read, and a browser's typed text never reaches the helper at all. Every rule is
tested against fake AT-SPI servers, and the recorder has run against the GTK 3, GTK 4
and Qt fixture apps and Debian's Chromium in private containers
(`fixtures/linux/spike/spike.sh`, stages `observe`, `observe-jammy` and
`observe-chromium`), driven there by a second helper's verbs. None of it has run on a
real GNOME desktop. This section runs it once on yours: Pop!_OS 22.04, GNOME 42, an
X11 session, at-spi2-core 2.44, ATK bridge 2.38.

Expected outcome in one line: the helper says nothing of an application not on its
list, records what you type in one that is (never a password and never a browser's
text), and names an application by the name the accessibility bus gives it.

> **Nothing here posts input.** The helper only listens. You type and click
> yourself, in the fixture apps and in your own applications. What you type in an
> application on the list is printed to your terminal and written to
> `/tmp/observe.ndjson`, so type nothing you would not want there, and delete the file
> at the end (step 7). Nothing here may be run by an agent.

## 0. Preconditions

* **The build**, from the branch with stage 4 on it:

  ```sh
  cd ~/src/compux && git switch fix/linux-recorder-review
  (cd native/compux && cargo build --release)
  CX=$PWD/native/compux/target/release/compux
  ```

* **The GTK 3 fixture** in its own terminal (as in M86 L1):
  `python3 fixtures/linux/fixture_gtk3.py --state-file /tmp/gtk3.json`.
* **The names on the bus**, read only (`GetChildren`, then one `Get` of each root's
  `Name`):

  ```sh
  A=$(busctl --user call org.a11y.Bus /org/a11y/bus org.a11y.Bus GetAddress | sed -e 's/^s "//' -e 's/"$//')
  for app in $(busctl --address="$A" call org.a11y.atspi.Registry /org/a11y/atspi/accessible/root \
      org.a11y.atspi.Accessible GetChildren | grep -o '":[0-9.]*"' | tr -d '"'); do
    printf '%s  ' "$app"
    busctl --address="$A" get-property "$app" /org/a11y/atspi/accessible/root org.a11y.atspi.Accessible Name
  done
  ```

  Write down each name: the fixture's (probably `fixture_gtk3.py`), your text
  editor's, your terminal's, and Firefox's if it is listed at all.
* **The observer**, one per step, keeping its input open until you press ctrl-D,
  which ends it:

  ```sh
  observe() {
    { printf '%s\n' "{\"type\":\"request\",\"request_id\":\"o\",\"action\":\"observe_start\",\"params\":{\"apps\":$1}}"; cat; } \
      | "$CX" | tee /tmp/observe.ndjson
  }
  ```

## 1. Nothing from an application not on the list (fails fastest)

```sh
observe '["Nothing By This Name"]'
```

The first line is `{"type":"ack","action":"observe_start","ok":true,"protocol_version":12}`.
Click into the fixture's text field, type a word, and switch to your editor and type
there too. **No further line appears.** Press ctrl-D.

## 2. The fixture on the list

```sh
observe '["fixture_gtk3.py"]'
```

Use the fixture's name as step 0 printed it. Click the fixture's window, then its
text field, and type `hello`.

* `app.activated` and `window.focused` with `"window_title": "Compux Fixture GTK3"`
  appear when its window becomes active.
* `focus.changed` with `"role": "entry"` and the field's label appears when you click
  the field.
* About a second after you stop typing, `field.value` appears with `"text": "hello"`
  and `"char_len": 5`.

Click the secure field and type a few characters. An `observer.gap` with
`"gap_reason": "secure_input"` and a `field.value` with `"content_withheld": true`
and no `text` appear. **What you typed is on no line.**

Switch to an application not on the list, then back to the fixture. Nothing appears
while you are away. On your return, `app.activated` appears again, with no
`prev_bundle_id`. Press ctrl-D.

## 3. Your own editor and terminal

Run `observe` with the two names step 0 gave (a GTK application's is its program name,
`gnome-text-editor` rather than "Text Editor", but use what step 0 printed). Type a line
in the editor and save the file: the
save's new window title arrives as `window.title_changed`. Run `ls` in the terminal,
then click back into the editor: a `field.value` with `"role": "terminal"`,
`"content_withheld": true` and a `char_len` arrives, with **no `text`**. A terminal's
text is never read, since a prompt's password is marked by no role. Write down whether
each one records, and what its `role` is. Press ctrl-D.

## 4. Firefox: titles yes, typed text never

Firefox publishes its tree only while accessibility is on in your session, and
compux never turns that on. If step 0 did not list Firefox, write that down and go
to step 5. Otherwise run `observe` with its name (`'["Firefox"]'`). Type in a page's
search box, then click elsewhere on the page.

* A `field.value` arrives with `"content_withheld": true`, `"private_state": "unknown"`,
  `"browser_id": "Firefox"` and a `char_len`, and with **no `text`**.
* One `observer.gap` with `"gap_reason": "private_unknown"` arrives, once.

Click the address bar, type a few letters and arrow down through the suggestions. Each
`focus.changed` on a suggestion carries its `role` and **no `field_label`**: a
suggestion is named by what you typed and the address it offers. The address bar
itself carries its label.

Open a private window (ctrl+shift+P) and do the same. The same withheld frame
arrives. Its window titles are recorded, as for any browser whose private state
compux cannot read. Write down the private window's `window_title`: it is the evidence
a later release would pin a marker from. Press ctrl-D.

## 5. An Electron or Chromium application

Run `observe` with VS Code's or Chrome's name, if step 0 listed it. Write down whether
anything arrives. Without `--force-renderer-accessibility` and `ACCESSIBILITY_ENABLED=1`
it publishes no tree, and nothing should. If it does publish one, its toolkit is
Chromium, so it is taken as a browser: a field it changed arrives withheld, its count
alone, never its text.

## 6. Through Fermix, once

Pin this build into a dev engine on this computer (the paired engine change), switch
computer history on for this computer with your editor on its list, and type for a
minute. Check that `/history status` names this computer's recorder as on, and that a
sitting reaches the server or this computer's own summarizer.

## 7. Restore

`rm /tmp/observe.ndjson /tmp/gtk3.json`, and close the fixture.

## 8. What this check cannot prove

* GNOME on Wayland: the recorder asks nothing of the display, so it should behave the
  same. No Wayland session is part of this check.
* Flatpak and Snap applications: their name on the bus is whatever the application
  says. Write down any that step 0 lists.
* A login after the helper started: the recorder asks for the bus again every 5 s for
  an hour after it is lost. A logout during step 2 should print
  `accessibility_bus_lost`, and after you log back in a new observation records again.
  Nothing here logs you out.
* The recorder's CPU cost over a working hour.
* GTK 4.20 or later: Pop!_OS 22.04 has GTK 4.6, so every one-line field of a GTK 4
  application there is counted, never read (step 3's editor, if it is a GTK 4 one,
  says its fields' counts only). A GTK 4.20 desktop reads them.

---

# Live check — one window, bound semantic (M119, protocol 13)

A semantic binding promises things about somebody else's window that no unit test
can keep: that `select_target` finds the one accessibility window of a real
application that is the window bound, that nothing of the window is ever captured,
and that a withdrawn Accessibility grant is said as such rather than read as a
window that closed. The seams are proved without a screen (`target.rs`, `main.rs`,
`wire.rs`); this is the half that needs a person.

Expected outcome in one line: a window bound `"mode":"semantic"` is listed by its
controls with no points, refuses everything that needs a picture or the pointer,
captures nothing at any step, and says `ax_binding_unavailable` while the grant is
withdrawn and works again under the same `target_id` once it is back.

> **Step 4 ACTS ON A REAL APPLICATION** through the accessibility API (a press).
> Nothing here moves the pointer, types, or starts a capture, but nothing here may
> be run by an agent either. Run it yourself, at the machine, with nothing
> confidential on screen.

## 0. Preconditions

* **Build both halves**, as the bound-window check above says: the helper with
  `cargo build --release`, and `compux-indicator` beside it (`hello` says
  `"indicator": "present"`).
* **Accessibility on the launching terminal**, with `COMPUX_DISCLAIMED=1` as in
  every section. Step 5 takes it away and gives it back. On macOS 27.3 a terminal
  not already in Accessibility takes it under System & App Protection Override, as
  the slice-2 section says: every application step 2 names at **At Any Time**
  (never Ask First), or Bypass System Protections for the sitting. macOS's own
  control indicator may appear; it is neither the screen-recording indicator step 2
  watches for nor the badge. Write down which pane the grant came from: whether the
  window match behaves the same under the Override is part of what this check
  records.
* **Screen Recording off for the launching terminal**, for the whole check. A
  semantic binding names its window by the window id its accessibility window gives
  (`_AXUIElementGetWindow`, a private macOS function), never by a title, so it needs
  Accessibility alone. If the terminal holds Screen Recording, turn it off first and
  write down that it did, to give it back after step 6. `{"action":"probe"}` must then
  say `"screen_capture": false` and `"input_control": true`.
* **The fixture application** (`scripts/build_fixture_app.sh`, as in the slice-4
  section), running with `--state-file /tmp/fixture.json`, for step 4.
* `cx.py` from the slice-2 section. Every `select_target` must now name `"mode"`:
  one without it is `invalid_argument` and binds nothing. Keep ONE sidecar for the
  whole check.

## 1. The handshake (10 seconds, fails fastest)

The first line must say `"protocol_version": 13`, and `capabilities` must carry
`"target_modes": ["semantic", "visual"]` and `"indicator": "present"`. A
`"target_modes": ["visual"]` says this macOS no longer has `_AXUIElementGetWindow`:
stop, write down the macOS version, and send
`{"action":"select_target","window_id":1,"mode":"semantic"}`, which must be refused
`semantic_binding_unavailable` with a detail that names the function.

## 2. The window match, on real applications (no input)

For each application below that this Mac has, bring one of its windows forward and
run, on the same sidecar:

```sh
COMPUX_DISCLAIMED=1 python3 /tmp/cx.py "$CX"
{"action":"windows","mode":"semantic"}
#   ... read the window's `id`, then:
{"action":"select_target","window_id":<id>,"mode":"semantic"}
{"action":"elements","target_id":"<the target_id it answered>"}
{"action":"release_target"}
```

The applications: the fixture app, TextEdit with a saved document, Finder, Safari
or Chrome, System Settings, an Electron application (VS Code or Slack), and two
windows of one application with the same title (two untitled TextEdit documents).
Without Screen Recording a row of another application's window has an empty
`title`: tell the windows apart by `app` and by which one is `"focused": true`
(the one in front).

For each, write down one row: the application, and what the selection answered.

* **Bound** is `"target_mode": "semantic"`, `"methods": ["ax"]`,
  `"ax_binding": "bound"`, no `observation_id` and no `data`; the badge comes up on
  the window. Its `elements` rows carry no `x`, `y` or `bounds`, and every control
  you can see is listed.
* **Refused** is `ax_binding_unavailable`, nothing bound and no badge. Copy its
  `detail` into the row: it says why, whether no accessibility window matched,
  several did, one named no window, or the application listed none or did not
  answer.

The `windows` listing itself has no `region` on any row and no `observation_id`.
At no point in this step, or any later one, may macOS show its screen-recording
indicator in the menu bar or ask for Screen Recording. If it does, stop: a
semantic binding captured something, and that is the defect this check exists to
find.

## 2b. Two windows at one frame, told apart (no input)

Open two Finder windows, one on Documents and one on Downloads, and give them one
frame: Window, Move & Resize, Fill on each (or drag both to the same place at the
same size). Click the Documents window, so it is in front.

```sh
{"action":"windows","mode":"semantic"}
#   ... two Finder rows, their `title` empty; the Documents window is the
#   one with "focused": true. Read both ids, then:
{"action":"select_target","window_id":<the focused one's id>,"mode":"semantic"}
{"action":"elements","target_id":"<its target_id>"}
{"action":"select_target","window_id":<the other one's id>,"mode":"semantic"}
{"action":"elements","target_id":"<its target_id>"}
{"action":"release_target"}
```

Both selections are **Bound** (`"ax_binding": "bound"`), neither `ambiguous`, and
the badge comes up over the window each one names. The first listing names what is
in Documents and nothing of Downloads; the second the other way round. A listing
that shows the other folder's files is the defect this step exists to find: write
down both listings. As in step 2, no screen-recording indicator and no prompt for
Screen Recording at any point: this session captures nothing.

## 3. Nothing needs a picture (no input)

Bind the fixture app's window semantic again, then:

```sh
{"action":"screenshot","target_id":"<its target_id>"}
{"action":"left_click","target_id":"<its target_id>","element_ref":"e1"}
{"action":"key","target_id":"<its target_id>","chord":"cmd+s"}
```

Each is refused `visual_binding_required` with a detail that says to work by
control or select the window again with mode visual. The click and the key carry a
receipt that says `"dispatch": "not_sent"` and `"target_mode": "semantic"`; the
screenshot, which sends nothing, carries none. The pointer does not move and
nothing is typed.

## 4. A press, by name (ACTS ON THE FIXTURE)

```sh
{"action":"press","target_id":"<its target_id>","element_ref":"<the fixture button's reference>"}
```

`/tmp/fixture.json` records the press. The receipt says `"input_method": "ax"`
and `"target_mode": "semantic"`, and the pointer did not move.

## 5. The grant withdrawn, and given back (no input)

With the fixture window still bound, switch off the grant the launching terminal
holds (step 0): its row in Privacy & Security, Accessibility, or, under System &
App Protection Override, the fixture app's row or Bypass System Protections. Then,
on the same sidecar:

```sh
{"action":"elements","target_id":"<its target_id>"}
```

It must be refused **`ax_binding_unavailable`**, never `target_unavailable`: the
window did not close. The detail says the accessibility window "refused to
answer" or "did not answer in time" and names the Accessibility grant. Write down
which, and whether it came at once or after a wait.

Switch that grant back on and send the same line. The same `target_id` must work
again, because every request proves the binding afresh. If it still refuses until
the helper is restarted, write that down: whether a grant given back reaches a
running helper is part of what this step records.

## 6. A hung application, a minimized window, a closed one (no input)

* `kill -STOP <the fixture's pid>`, then `{"action":"elements","target_id":"<its target_id>"}`:
  `ax_binding_unavailable`, "did not answer in time". `kill -CONT` it and send the
  line again: it works under the same `target_id`.
* Minimize the fixture window: `target_minimized`. Bring it back: it works again.
* Close the fixture window: `target_unavailable`, whatever the detail says. A
  window whose accessibility element names nothing says it "was closed", one the
  window server no longer lists says it "is gone", and a fixture that quit with
  its window says it is "no longer running": which one comes first depends on how
  the application closes it. Write down which, never `ax_binding_unavailable`.
  Only a new `select_target` binds again.

Give the terminal Screen Recording back now if step 0 took it away.

## 7. What this check still cannot prove

* **Every application.** Step 2 is a sample. An application whose accessibility
  windows answer no window id refuses to bind, and only a row in step 2 finds it.
* **A later macOS.** `_AXUIElementGetWindow` is private, and an update can remove
  it. Step 1 finds out: the helper then binds nothing semantic, and says so.
* **An application that hangs for longer than the accessibility timeout and then
  answers late.** Step 6 resumes it at once.

# Live check — waits woken by accessibility notifications (M119, change 8)

**The sitting, in plain steps.** About three and a half hours on one Mac, most of it
the bench running by itself; the times are estimates from the bench's own pacing.

1. **Build** (about 10 minutes, step 0): the baseline at the commit `m119/observer`
   branches from, which is the release candidate (`m119/semantic` as it would ship);
   the candidate at the tip of `m119/observer`; and the badge,
   `scripts/build_indicator.sh`, which writes `/tmp/compux-indicator` beside both.
2. **Grant and set up** (about 10 minutes, step 0): the terminal you run from needs the
   accessibility grant, from Accessibility if it was granted before macOS 27.3, or else
   from System & App Protection Override (TextEdit, Safari and Google Chrome at At Any
   Time, or Bypass System Protections for the sitting), as the slice-2 section says;
   write down which. Screen Recording off for it; TextEdit with one empty untitled
   document, Safari and Chrome with one window and one tab each; the fixture page, the
   menu tool and the bench.
3. **Practice round** (about 15 minutes, step 1): the handshake, every step twice, and
   the schedule gate. Go on only once the gate reads 22.
4. **Run 1** (about 40 minutes): steps 2 and 2b.
5. **Between runs 1 and 2** (about 35 minutes): steps 4 to 7, then the window-binding
   check above ("one window, bound semantic") on `/tmp/compux-baseline`, the same
   binary this check measures as its baseline. It touches nothing this check uses.
6. **Run 2** (about 40 minutes), an hour after run 1 began: steps 2 and 2b.
7. **Run 3** (about 40 minutes), an hour after run 2 began: steps 2 and 2b.
8. **Last** (about 30 minutes): step 3, the quiet 25-second waits. Then fill in step 8.

On macOS a wait on `value`, `window_title` or `menu_open` now looks once first, and only
when that look does not find its condition holding does it subscribe, for as long as it
waits, to the notifications that announce its kind's changes and nothing else:
`AXValueChanged` on the control and on the application for `value`; `AXTitleChanged`,
`AXFocusedWindowChanged`, `AXMainWindowChanged` and `AXWindowCreated` for
`window_title`; `AXMenuOpened` for `menu_open` (PROTOCOL.md §5.1). Its second look comes
100 ms after the first, as the poll's would, or as soon as subscribing ends when that
took longer. A wait shorter than 200 ms subscribes to nothing: its one look after the
first, at 100 ms, is one no notification could bring sooner. After that, only when the
application took every name does the wait look every 250 ms where it used to look every
100 ms, and a notification brings the next look forward: to 100 ms after the last look
began when it comes before then, where the poll would have looked anyway, else to 25 ms
after it. The look after one a notification brought comes 100 ms later, not at the tick,
and earns no such follow-up itself. A name the application does not take puts the wait
back on the 100 ms poll and writes one line on stderr; a broken system refuses the wait
after its first look. Every other kind subscribes to nothing and looks every 100 ms, as
before. The watch changes when a wait looks, never what it answers.

The schedule is proved in scripted time (`semantic.rs`, `ax.rs`, `main.rs`): a quiet
five-second wait looks 22 times where the poll looks 51; a wait whose condition already
holds looks once and subscribes to nothing, and so does one shorter than 200 ms; a
change made while the wait subscribes is read at the poll's mark; a notification before
the poll's mark is read at the mark and one after it 25 ms later, and what becomes
readable a moment after its notification is read 100 ms after the look that notification
brought; a name not taken, a busy or missing control, a wait with no time left and a
pause while subscribing all leave the wait on the poll or end it, with every name taken
removed; a park refused mid-wait refuses the wait. What no test here can prove is what
real applications post, and what that buys in real time, messages and CPU. **Nothing has
been measured yet: no number in this branch is a claim until this section has been
run.**

What the schedule predicts, so that a real gain can be told from a notification that
never came. A change that lands at a random moment of the schedule is read by the poll
0 to 100 ms after it (p50 about 50 ms, p95 about 95 ms, plus one look). The candidate
looks between ticks 250 ms apart; four times in ten the change lands within 100 ms of
the last look and is read where the poll would have read it, and six times in ten it is
read 25 ms after its notification: p50 about 25 ms, p95 about 88 ms, plus one look and
the notification's own delivery. So the gain to look for is about 25 ms at p50 and
little at p95. A candidate row near 125 ms at p50 and 240 ms at p95 is a wait whose
application took the names and never posted: it waited the tick, and is slower than the
baseline. A wait whose condition already holds costs both builds one look. A quiet five
seconds costs 51 looks on the poll against 22, and a quiet 25 seconds 251 against 102;
on `window_title` that is 153 messages against 74 (753 against 314 over 25 s), and on
`value` 255 against 114 (1255 against 514). The baseline reaches fewer: it sleeps 100 ms
less its look in 25 ms slices, each slice runs a little late, and it takes about 48 to
51 looks in 5 s and about 240 in 25 s. An idle wake-up, a notification for a change
the wait does not read, costs the candidate two looks: the one it brings and the one
100 ms after it.

Expected outcome in one line: on one Mac, with the builds alternated, the candidate
answers `window_title` and `value` changes on TextEdit, Safari and Chrome sooner at p50
than the baseline and never later, answers a condition that already holds as soon as
the baseline does, takes fewer looks, messages and application CPU on a quiet wait,
answers a Stop, a quit and a stopped or busy application as the baseline does, spending
at most 100 ms more outside its looks (its removals), and refuses only where the system
is broken.

> **Nothing here sends a key or a pointer event.** The bench presses a menu through
> accessibility (`/tmp/menupress`), sets TextEdit's text and its window's title through
> AppleScript, points a browser tab at a page, stops TextEdit and Safari for moments,
> quits Safari, and asks you to take a grant away. Agents never run this section: run it
> yourself, at the machine.

## 0. Preconditions

* **Two release builds that differ only by this change**, from one checkout: the
  baseline at the commit `m119/observer` branches from, which polls, and the candidate
  at the tip of `m119/observer`.

  ```sh
  cd <checkout>/native/compux
  git switch --detach "$(git merge-base m119/semantic m119/observer)" \
    && cargo build --release && cp target/release/compux /tmp/compux-baseline
  git switch m119/observer && cargo build --release && cp target/release/compux /tmp/compux-candidate
  ../../scripts/build_indicator.sh
  ```

  The baseline is the release candidate: `m119/semantic` as it would ship without this
  change. It is also the binary the section above (one window, bound semantic) runs on;
  run that section's steps on this same `/tmp/compux-baseline`, in the same sitting, so
  the build measured here as the baseline is the one that check passed. That section
  needs the badge beside the helper: `build_indicator.sh` writes `/tmp/compux-indicator`
  by default, which is beside both builds; without it `hello` says `"indicator":
  "missing"` and its step 1 fails.

  Sign both the same way, both with the release identity or both ad-hoc
  (`codesign -s - -f <binary>`), never one of each: the signature decides what macOS
  lets each do and what each costs to start.
* **One Mac and one setup for every row:** on power, Low Power Mode off, the same
  display and scale, nothing else busy (no build, no backup, no indexing). Open
  TextEdit with exactly one untitled document, never saved and empty, Safari with one
  window and one tab, and Google Chrome with one window and one tab; close every other
  app that draws web content (Mail, Messages, other Chromium apps), because the CPU rows
  count every WebKit web content process and every Chrome renderer. Chrome is the
  Chromium row and is installed on this Mac; on another Mac install Google Chrome, or
  change `APPS` and `HELPERS` at the top of the bench for another Chromium app. The bench
  writes into TextEdit's document and retitles its window, so it stops before anything
  else unless TextEdit holds exactly one document, never saved, whose text is empty or a
  `Ready-` tag a bench run left.
* **Accessibility on the launching terminal**, and `COMPUX_DISCLAIMED=1`, as in every
  section. The first AppleScript line for each app asks once for leave to control it:
  allow TextEdit, Safari and Google Chrome. On macOS 27.3 a terminal not already in
  Accessibility takes the grant under System & App Protection Override, as the slice-2
  section says: TextEdit, Safari and Google Chrome, which are also the apps the menu
  tool presses, each at **At Any Time** (never Ask First: a prompt mid-row spoils the
  row), or Bypass System Protections for the sitting, removed afterwards. macOS's own
  control indicator may appear; it is not compux's badge. Write down which pane the
  grant came from (step 8).
* **The fixture page.** It changes once, at the moment its URL names: its title becomes
  the tag the URL names, and so does its one field's value. Because the moment is in
  the URL, the time from the change to the answer is read on one clock.

  ```sh
  cat > /tmp/compux-wait.html <<'EOF2'
  <!doctype html><title>Waiting</title>
  <input aria-label="compux-field">
  <script>
  const query = new URLSearchParams(location.search);
  const at = Number(query.get('at')), tag = query.get('tag');
  setTimeout(() => {
    document.title = tag;
    document.querySelector('input').value = tag;
  }, Math.max(0, at - Date.now()));
  </script>
  EOF2
  ```

* **The menu tool.** It opens and closes one menu of an application's menu bar through
  the accessibility API, a press and never a key or the pointer, and stamps the moment
  it pressed. Build it once:

```sh
cat > /tmp/menupress.swift <<'SWIFTEOF'
// Opens or closes one menu of an application's menu bar through the
// accessibility API: a press, not a key or the pointer. `open` stamps the
// moment it presses, in ms on the wall clock, and gives the press 50 ms, so it
// returns while the menu stays open. `close` cancels the open menu.
import ApplicationServices
import Foundation

func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}

func children(_ element: AXUIElement) -> [AXUIElement] {
    return (attribute(element, kAXChildrenAttribute) as? [AXUIElement]) ?? []
}

func menuBarItem(_ pid: pid_t, _ title: String) -> AXUIElement? {
    guard let bar = attribute(AXUIElementCreateApplication(pid), kAXMenuBarAttribute) else {
        return nil
    }
    let items = children(bar as! AXUIElement)
    return items.first { (attribute($0, kAXTitleAttribute) as? String) == title }
}

let args = CommandLine.arguments
guard args.count == 4, let pid = pid_t(args[2]) else {
    print("usage: menupress open|close <pid> <menu title>")
    exit(2)
}
guard let item = menuBarItem(pid, args[3]) else {
    print("no menu bar item \(args[3]) in pid \(pid)")
    exit(1)
}
switch args[1] {
case "open":
    AXUIElementSetMessagingTimeout(item, 0.05)
    let pressed = Date().timeIntervalSince1970 * 1000
    let code = AXUIElementPerformAction(item, kAXPressAction as CFString)
    print(String(format: "%.1f %d", pressed, code.rawValue))
case "close":
    let code = children(item).first.map { AXUIElementPerformAction($0, kAXCancelAction as CFString) }
    print(code?.rawValue ?? AXError.noValue.rawValue)
default:
    print("usage: menupress open|close <pid> <menu title>")
    exit(2)
}
SWIFTEOF
xcrun swiftc -O -o /tmp/menupress /tmp/menupress.swift
```

* **The bench script.** It keeps one sidecar of each build for a whole step, swaps which
  build goes first every round, and reports each build's first wait apart, as cold. For
  a browser row it points the tab at the page with the change 1.5 to 2 s ahead and
  sends the wait 0.6 s after; for a TextEdit row and every `menu_open` row it sends the
  wait, then 0.3 to 0.8 s later makes the change itself and stamps it. The 500 ms spread
  covers two of the candidate's ticks, so no phase of either schedule is favoured. A
  TextEdit `window_title` row retitles TextEdit's one window (`name of window 1`, which
  TextEdit's scripting dictionary marks writable), so it measures `AXTitleChanged` on
  the window the wait reads, as the browser rows do. If TextEdit refuses the retitle,
  osascript fails and the bench stops on that row, loud: leave the TextEdit
  `window_title` rows out and decide `window_title` on the browser rows. Touch nothing
  while it runs.

  A wait is **invalid**, counted and left out, never averaged in, when it was refused,
  when it was sent at or after its change, when the change took more than 50 ms to make
  (its moment is not known), when it was not met, or when it was answered before its
  change. A refused wait is printed as `refused: <error>: <detail>`, never as not met,
  and on a healthy system the bench marks it `FINDING`: write it down, with its detail.

  **Names taken** are read from the candidate's stderr: it writes one line whenever a
  wait on an announced kind ends up on the poll (`… not taken (AXError …)` or `no time
  left to subscribe …`), so a wait with no such line took every name, unless its first
  look answered it, in which case it subscribed to nothing (`unsubscribed`). The report
  gives the candidate's announced, unsubscribed and poll waits apart, with the line that
  put each poll wait there, so a wait on the poll never counts as announced.

  **Messages per wait** are derived, because a `wait_for` reply carries `looks` and
  `waited_ms` but no message count. A look on a wait with no target costs 5 messages on
  `value` (the control's facts, then its value) and 3 on `window_title` (the focused
  window, then its facts); subscribing costs nothing when the first look answered the
  wait, 2 per name when every name was taken (an add and a removal: 4 on `value`, 8 on
  `window_title`), 2k + 1 when the name at position k (from 0) was not taken, and 2k when
  time ran out before it. That is exact for those two kinds, except for a removal a busy
  or stopped application did not answer within its budget (stderr says so). It cannot be
  done honestly for `menu_open`: a look walks the menus that are open, so its cost
  depends on the menu, and those rows print `n/a`. An exact count for every kind would
  need an `ax_messages` field on the `wait_for` reply, as `elements` carries; this change
  adds no wire, so that is left as an option.

  **Time outside the looks.** A reply's `waited_ms` ends at the wait's last look, and
  the candidate removes its watch after that, before it replies. So `answered − sent −
  waited_ms`, which the bench prints as `outside_ms`, is the time a wait spent outside
  its looks: the request's own work before the first, and the candidate's removals
  after the last. Where Safari is stopped or quits, or TextEdit is busy, the wall time
  says little: a title look on a stopped application waits out its 1 s timeout, and
  the last one can begin just before the deadline. Steps 5 to 7 compare `outside_ms`
  instead. They pass when every candidate wait's is at most the baseline's median plus
  120 ms: 100 ms for removals, and about 20 for noise. The bench prints that verdict.
  A removal that ignored its timeout would show as a second or more.

  **A listing lasts 30 s** (`ttl_ms`). The steps whose waits name a listing of Safari
  (5 and 7) send every such wait within that; a wait answered `expired_observation` was
  sent too late, which is the bench's timing and not a finding: run the step again.

```sh
cat > /tmp/waitbench.py <<'PYEOF'
import contextlib, json, math, os, queue, random, re, signal, statistics, subprocess, sys, threading, time

BUILDS = {"baseline": sys.argv[1], "candidate": sys.argv[2]}
STEP = sys.argv[3]
ARGS = sys.argv[4:]
APPS = {"textedit": "TextEdit", "safari": "Safari", "chrome": "Google Chrome"}
PAGE = "file:///tmp/compux-wait.html?at=%d&tag=%s"
FIELD = {"role": "textfield", "name": "compux-field"}
HELPERS = {"textedit": (), "safari": ("com.apple.WebKit.WebContent",),
           "chrome": ("Google Chrome Helper (Renderer)",)}
MENU = "View"
# What each kind asks for, in the order the candidate asks (PROTOCOL.md 5.1).
NEEDS = {
    "value": [("AXValueChanged", "application"), ("AXValueChanged", "control")],
    "title": [("AXTitleChanged", "application"), ("AXFocusedWindowChanged", "application"),
              ("AXMainWindowChanged", "application"), ("AXWindowCreated", "application")],
    "menu": [("AXMenuOpened", "application")],
}
# Accessibility messages one look sends, from the code: a value look reads the
# control's facts (2) and its value (3); a title look asks for the focused window
# (1) and reads its facts (2). A menu look walks the menu: no fixed number.
PER_LOOK = {"value": 5, "title": 3, "menu": None}
NOT_TAKEN = re.compile(r"compux: wait: pid \d+: (\S+) on the (\w+) not taken \(AXError (-?\d+)\)")
NO_TIME = re.compile(r"compux: wait: pid \d+: no time left to subscribe to (\S+) on the (\w+)")
# Tags are this run's own, so a title or a text an earlier run left behind never
# meets a wait of this one.
TAG = "Ready-%x-%%04d" % int(time.time())
TAG_SHAPE = re.compile(r"^Ready-[0-9a-f]+-\d{4}$")
COUNTER = iter(range(1, 10_000))
# A change that took longer than this to make has no known moment.
CHANGE_MS = 50


def leave(number, _frame):
    """SIGTERM and SIGHUP leave through every `finally`, as Ctrl-C does, so an
    application the bench stopped is always let run again."""
    sys.exit(128 + number)


signal.signal(signal.SIGTERM, leave)
signal.signal(signal.SIGHUP, leave)


def now_ms():
    return time.time() * 1000


def osa(script, js=False):
    command = ["osascript"] + (["-l", "JavaScript"] if js else []) + ["-e", script]
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout.strip()


def pid_of(app):
    pids = subprocess.run(["pgrep", "-x", APPS[app]], capture_output=True, text=True).stdout.split()
    assert len(pids) == 1, (app, pids)
    return int(pids[0])


@contextlib.contextmanager
def stopped(app):
    """The application stopped for the block and let run again on every way out
    of it: an error, Ctrl-C, SIGTERM or SIGHUP."""
    target = pid_of(app)
    try:
        os.kill(target, signal.SIGSTOP)
        yield
    finally:
        os.kill(target, signal.SIGCONT)


def seconds(text):
    total = 0.0
    for part in text.strip().split(":"):
        total = total * 60 + float(part)
    return total


def cpu_s(pid):
    return seconds(subprocess.run(["ps", "-o", "time=", "-p", str(pid)], capture_output=True,
                                  text=True, check=True).stdout)


def app_cpu_s(app):
    """CPU time of the application and of the processes that answer for its web
    content (a browser's accessibility tree is served there): every one of them,
    so keep other WebKit and Chromium apps closed."""
    listed = subprocess.run(["ps", "-A", "-o", "time=,comm="], capture_output=True, text=True,
                            check=True).stdout
    total = 0.0
    for line in listed.splitlines():
        used, _, command = line.strip().partition(" ")
        command = command.strip()
        if os.path.basename(command) == APPS[app] or any(h in command for h in HELPERS[app]):
            total += seconds(used)
    return total


class Sidecar:
    """One helper for the whole run. Its stdout and stderr are read as they come,
    so a reply is stamped when it arrives and a stderr line is kept with the wait
    it belongs to."""

    def __init__(self, path):
        self.side = subprocess.Popen([path], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=subprocess.PIPE, env=os.environ.copy(), text=True,
                                     bufsize=1)
        self.frames, self.lines = queue.Queue(), queue.Queue()
        threading.Thread(target=self.read_frames, daemon=True).start()
        threading.Thread(target=self.read_lines, daemon=True).start()
        self.seq, self.envelope = 0, {}
        hello = self.call({"action": "hello", "protocol_version": 13})[1]
        assert hello.get("protocol_version") == 13, hello
        self.envelope = {"sidecar_generation": hello["sidecar_generation"],
                         "session_generation": 1, "authorization_generation": 1}

    def read_frames(self):
        for line in self.side.stdout:
            self.frames.put((now_ms(), json.loads(line)))

    def read_lines(self):
        for line in self.side.stderr:
            self.lines.put(line.rstrip("\n"))

    def send(self, body, kind="request"):
        self.seq += 1
        frame = {"type": kind, "request_id": "r%d" % self.seq}
        if kind == "request":
            frame["deadline_ms"] = 30000
            frame.update(self.envelope)
        frame.update(body)
        sent = now_ms()
        self.side.stdin.write(json.dumps(frame) + "\n")
        self.side.stdin.flush()
        return sent

    def recv(self):
        """The next response or acknowledgement. A session event (the badge's own
        Pause) is printed and passed over, ten at most."""
        for _ in range(10):
            stamped = self.frames.get(timeout=40)
            if stamped[1].get("type") != "session_event":
                return stamped
            print("session event: %s" % json.dumps(stamped[1]))
        raise RuntimeError("ten session events in a row")

    def call(self, body):
        self.send(body)
        return self.recv()

    def stderr(self):
        time.sleep(0.05)
        out = []
        while not self.lines.empty():
            out.append(self.lines.get_nowait())
        return out


def outcome(reply):
    """What a wait answered. A refusal is said with its error and detail, never
    read as not met."""
    if reply.get("ok") is False:
        return "refused: %s: %s" % (reply.get("error"), reply.get("detail"))
    return "met" if reply.get("met") else "not met"


def outside(sent, answered, reply):
    """The time a wait spent outside its looks, before its first and after its
    last: `waited_ms` ends at the last look, and the candidate removes its watch
    after that, before it replies. None for a refusal, which has no `waited_ms`."""
    if reply.get("ok") is False:
        return None
    return round(answered - sent - reply.get("waited_ms", 0))


def verdict(rows):
    """Every candidate wait's time outside its looks against the baseline's
    median: removing may add 100 ms, and about 20 more is noise. A removal that
    ignored its timeout would show as a second or more."""
    times = {name: [row["outside_ms"] for row in group if row["outside_ms"] is not None]
             for name, group in rows.items()}
    if not times["baseline"] or not times["candidate"]:
        print("   outside_ms: not compared, a build answered nothing but refusals")
        return
    base, worst = statistics.median(times["baseline"]), max(times["candidate"])
    print("   outside_ms: baseline median %.0f, candidate max %.0f: %s"
          % (base, worst, "pass" if worst <= base + 120 else "FAIL, more than 120 ms over"))


def schedule(lines, kind, looks):
    """`announced`, `unsubscribed`, or `poll` and why. A wait answered by its
    first look subscribes to nothing; the candidate writes a line whenever an
    announced kind's wait ends up on the poll, so any other wait with no line
    took every name. Also how many registrations it took and whether one add
    was refused."""
    if looks <= 1:
        return "unsubscribed", 0, 0
    for line in lines:
        for pattern, refused in ((NOT_TAKEN, 1), (NO_TIME, 0)):
            match = pattern.search(line)
            if match:
                taken = NEEDS[kind].index((match.group(1), match.group(2)))
                return "poll: " + line.split(": ", 3)[-1], taken, refused
    return "announced", len(NEEDS[kind]), 0


def messages(build, kind, looks, lines):
    if PER_LOOK[kind] is None:
        return None
    reads = looks * PER_LOOK[kind]
    if build == "baseline":
        return reads
    _, taken, refused = schedule(lines, kind, looks)
    return reads + 2 * taken + refused


def ready(app):
    """Brings the application to the front. TextEdit must hold exactly one
    document, never saved, whose text is empty or a tag a bench run wrote: the
    bench writes into that document, and must never write into another."""
    osa('tell application "%s" to activate' % APPS[app])
    if app == "textedit":
        osa('tell application "TextEdit" to if (count of documents) = 0 then make new document')
        held = json.loads(osa('JSON.stringify(Application("TextEdit").documents().map('
                              'd => [d.path(), d.text()]))', js=True))
        alone = len(held) == 1 and held[0][0] is None
        if not (alone and (held[0][1] == "" or TAG_SHAPE.match(held[0][1]))):
            sys.exit("TextEdit holds %d document(s): it must hold one, never saved, empty or "
                     "holding only a Ready- tag. Close or empty the rest, then run again."
                     % len(held))
    time.sleep(1.0)


def navigate(app, at, tag):
    url = PAGE % (at, tag)
    if app == "safari":
        osa('tell application "Safari" to set URL of front document to "%s"' % url)
    else:
        osa('tell application "Google Chrome" to set URL of active tab of front window to "%s"' % url)


def listing(side, query):
    _, listed = side.call({"action": "elements", "scope": "window", "query": query})
    found = listed.get("elements") or []
    if len(found) != 1:
        return None
    return {"observation_id": listed["observation_id"]}, found[0]["element_ref"]


def safari_listed(sides):
    """Each sidecar lists Safari's page while Safari is in front, so a wait that
    names that listing reads Safari wherever focus goes after. A listing lasts
    30 s (`ttl_ms`): every wait that names it must be sent within that."""
    named = {}
    for name, side in sides.items():
        listed = listing(side, FIELD)
        if listed is None:
            sys.exit("%s did not list the page's one field: is Safari showing the page?" % name)
        named[name] = listed[0]
    return named


def condition(side, app, kind, tag):
    if kind == "title":
        return {"kind": "window_title", "contains": tag}, {}
    if kind == "menu":
        return {"kind": "menu_open"}, {}
    query = {"role": "textarea"} if app == "textedit" else FIELD
    listed = listing(side, query)
    if listed is None:
        return None, None
    named, ref = listed
    return {"kind": "value", "element_ref": ref, "value": tag}, named


def drive(app, kind, tag):
    """Makes the change now, from the bench: (when it began, when it was done).
    A TextEdit title is a retitle of its one window, which its scripting
    dictionary marks writable (NSCoreSuite: a window's name has no ReadOnly). A
    TextEdit that refuses it fails osascript, which stops the bench on that row."""
    if kind == "menu":
        pressed, _code = subprocess.run(["/tmp/menupress", "open", str(pid_of(app)), MENU],
                                        capture_output=True, text=True).stdout.split()
        return float(pressed), float(pressed)
    change = {"value": 'te.documents[0].text = "%s"' % tag,
              "title": 'te.windows[0].name = "%s"' % tag}[kind]
    stamps = osa('const te = Application("TextEdit"); const t0 = Date.now(); %s; '
                 '`${t0} ${Date.now()}`' % change, js=True)
    t0, t1 = stamps.split()
    return float(t0), float(t1)


def undo(app, kind):
    if kind == "menu":
        subprocess.run(["/tmp/menupress", "close", str(pid_of(app)), MENU], capture_output=True)
        time.sleep(0.3)


def judged(build, kind, sent, change, answered, reply, lines):
    looks = reply.get("looks", 0)
    why = None
    if reply.get("ok") is False:
        why = outcome(reply)
    elif sent >= change[0]:
        why = "sent after its change"
    elif change[1] - change[0] > CHANGE_MS:
        why = "change moment uncertain"
    elif not reply.get("met"):
        why = "not met"
    elif answered < change[0]:
        why = "answered before its change"
    return {"invalid": why, "late": answered - change[0], "looks": looks, "lines": lines,
            "schedule": schedule(lines, kind, looks)[0] if build == "candidate" else "poll",
            "messages": messages(build, kind, looks, lines), "reply": reply}


def one(build, side, app, kind):
    """The wait first, then the change, at a moment spread over 500 ms: two of
    the candidate's ticks, so no phase of either schedule is favoured."""
    tag = TAG % next(COUNTER)
    paged = app != "textedit" and kind != "menu"
    if paged:
        at = int(now_ms() + random.uniform(1500, 2000))
        navigate(app, at, tag)
        time.sleep(0.6)
    until, named = condition(side, app, kind, tag)
    if until is None:
        return {"invalid": "the field was not listed once"}
    sent = side.send({"action": "wait_for", "until": dict(until, timeout_ms=5000), **named})
    if paged:
        change = (at, at)
    else:
        time.sleep(random.uniform(0.3, 0.8))
        change = drive(app, kind, tag)
    answered, reply = side.recv()
    lines = side.stderr()
    undo(app, kind)
    return judged(build, kind, sent, change, answered, reply, lines)


def held_one(build, side, app, kind):
    """The change first, then the wait: its first look answers it, and the
    candidate subscribes to nothing."""
    tag = TAG % next(COUNTER)
    if app != "textedit" and kind != "menu":
        navigate(app, int(now_ms()), tag)
        time.sleep(1.0)
    else:
        drive(app, kind, tag)
        time.sleep(0.3)
    until, named = condition(side, app, kind, tag)
    if until is None:
        return {"invalid": "the field was not listed once"}
    sent = side.send({"action": "wait_for", "until": dict(until, timeout_ms=5000), **named})
    answered, reply = side.recv()
    lines = side.stderr()
    undo(app, kind)
    looks = reply.get("looks", 0)
    why = None
    if reply.get("ok") is False or not reply.get("met"):
        why = outcome(reply)
    elif looks != 1:
        why = "not held at its first look"
    return {"invalid": why, "late": answered - sent, "looks": looks, "lines": lines,
            "schedule": schedule(lines, kind, looks)[0] if build == "candidate" else "poll",
            "messages": messages(build, kind, looks, lines), "reply": reply}


def stats(label, rows, what):
    late = sorted(row["late"] for row in rows)
    counted = [row["messages"] for row in rows if row["messages"] is not None]
    p95 = statistics.quantiles(late, n=20, method="inclusive")[-1] if len(late) > 1 else late[0]
    print("%-9s %-12s n=%d  %s p50=%.0f p95=%.0f max=%.0f ms  looks=%.1f  messages/wait=%s"
          % ("", label, len(rows), what, statistics.median(late), p95, late[-1],
             statistics.mean(row["looks"] for row in rows),
             "%.1f" % statistics.mean(counted) if counted else "n/a"))


def summary(build, rows, what):
    """One line for every valid wait, then one per schedule: a candidate wait that
    ended up on the poll is reported apart and never counted as announced. A
    refusal is a finding on a healthy system, and is said as one."""
    valid = [row for row in rows if row["invalid"] is None]
    invalid = {}
    for row in rows:
        if row["invalid"]:
            invalid[row["invalid"]] = invalid.get(row["invalid"], 0) + 1
    print("%-9s valid %d of %d, invalid: %s" % (build, len(valid), len(rows), invalid or "none"))
    refusals = sum(n for why, n in invalid.items() if why.startswith("refused: "))
    if refusals:
        print("%-9s FINDING: %d refused on a healthy system" % ("", refusals))
    if len(valid) < 2:
        print("%-9s too few valid waits to report" % "")
        return
    stats("all", valid, what)
    groups = {}
    for row in valid:
        groups.setdefault(row["schedule"], []).append(row)
    if build == "candidate":
        for label, group in sorted(groups.items()):
            stats(label if label in ("announced", "unsubscribed") else "poll", group, what)
            if label.startswith("poll: "):
                print("%-9s   why: %s" % ("", label[len("poll: "):]))


def alternated(sides, rounds, run):
    """Each build's first wait is cold and reported apart; the order swaps every
    round."""
    rows = {name: [] for name in sides}
    cold, order = {}, list(sides)
    for _ in range(rounds + 1):
        for name in order:
            row = run(name, sides[name])
            if name in cold:
                rows[name].append(row)
            else:
                cold[name] = row
        order.reverse()
    return cold, rows


def timed(app, kind, rounds, run, label, what):
    ready(app)
    sides = {name: Sidecar(path) for name, path in BUILDS.items()}
    cold, rows = alternated(sides, rounds, lambda name, side: run(name, side, app, kind))
    print("== %s %s%s" % (app, kind, label))
    for name in sides:
        print("%-9s cold: %s" % (name, json.dumps({k: cold[name].get(k) for k in
                                                     ("invalid", "late", "looks", "schedule")})))
        summary(name, rows[name], what)


def quiet(app, rounds, timeout_s):
    """Waits that are never met: looks, messages and CPU. A candidate looks at
    0, 100, then every 250 ms and at the deadline; each look above that count
    is the application waking it while idle. The baseline's count is a most:
    its 100 ms sleeps run a little late, so it falls short of it."""
    ready(app)
    if app != "textedit":
        navigate(app, int(now_ms() + 3_600_000), "never-shown")
        time.sleep(1.0)
    ms = timeout_s * 1000
    schedules = {"baseline": ms // 100 + 1, "candidate": 2 + math.ceil((ms - 100) / 250)}
    sides = {name: Sidecar(path) for name, path in BUILDS.items()}
    for kind in ("title", "value", "menu"):
        def run(name, side):
            until, named = condition(side, app, kind, "never-shown")
            if until is None:
                return {"outcome": "the field was not listed once"}
            app_cpu, own_cpu = app_cpu_s(app), cpu_s(side.side.pid)
            side.send({"action": "wait_for", "until": dict(until, timeout_ms=ms), **named})
            _, reply = side.recv()
            lines = side.stderr()
            looks = reply.get("looks", 0)
            return {"outcome": outcome(reply), "error": reply.get("error"), "looks": looks,
                    "extra_looks": looks - schedules[name],
                    "app_cpu_ms": round((app_cpu_s(app) - app_cpu) * 1000),
                    "helper_cpu_ms": round((cpu_s(side.side.pid) - own_cpu) * 1000),
                    "messages": messages(name, kind, looks, lines),
                    "schedule": schedule(lines, kind, looks)[0] if name == "candidate" else "poll"}
        _, rows = alternated(sides, rounds, run)
        print("== %s quiet %s (%d s, never met; a quiet schedule looks %s, the baseline's at most)"
              % (app, kind, timeout_s, schedules))
        for name in sides:
            for row in rows[name]:
                print("%-9s %s" % (name, json.dumps(row)))


def stop(rounds):
    ready("safari")
    sides = {name: Sidecar(path) for name, path in BUILDS.items()}

    def run(name, side):
        side.send({"action": "wait_for",
                   "until": {"kind": "window_title", "contains": "never-shown", "timeout_ms": 5000}})
        time.sleep(0.7)
        paused = side.send({"action": "pause"}, kind="control")
        frames = [side.recv(), side.recv()]
        ack = next(frame for _, frame in frames if frame.get("type") == "control_ack")
        answered, reply = next((t, frame) for t, frame in frames if frame.get("type") == "response")
        side.send({"action": "resume", "authorization_generation": ack["authorization_generation"]},
                  kind="control")
        _, resumed = side.recv()
        side.envelope["authorization_generation"] = resumed["authorization_generation"]
        return {"pause_to_reply_ms": round(answered - paused), "outcome": outcome(reply),
                "lines": side.stderr()}
    _, rows = alternated(sides, rounds, run)
    print("== a Stop during a watched wait (Safari, window_title)")
    for name in sides:
        for row in rows[name]:
            print("%-9s %s" % (name, json.dumps(row)))


def reopened_safari():
    subprocess.run(["open", "-a", "Safari"], check=True)
    time.sleep(3)
    ready("safari")
    navigate("safari", int(now_ms() + 3_600_000), "never-shown")
    time.sleep(1.0)


def safari_quit():
    osa('tell application "Safari" to quit')
    for _ in range(50):
        if not subprocess.run(["pgrep", "-x", "Safari"], capture_output=True).stdout:
            return
        time.sleep(0.1)
    sys.exit("Safari did not quit within 5 s")


def quit_mid_wait(name):
    reopened_safari()
    side = Sidecar(BUILDS[name])
    sent = side.send({"action": "wait_for",
                      "until": {"kind": "window_title", "contains": "never-shown", "timeout_ms": 3000}})
    time.sleep(0.8)
    osa('tell application "Safari" to quit')
    answered, reply = side.recv()
    row = {"after_ms": round(answered - sent), "waited_ms": reply.get("waited_ms"),
           "looks": reply.get("looks"), "outside_ms": outside(sent, answered, reply),
           "outcome": outcome(reply), "reply": reply, "lines": side.stderr()}
    side.side.stdin.close()
    return row


def quit_before_wait(name):
    """The wait names a listing of a Safari that has since quit: the candidate's
    first look, then its observer, meet a dead pid."""
    reopened_safari()
    side = Sidecar(BUILDS[name])
    named = safari_listed({name: side})[name]
    safari_quit()
    sent = side.send({"action": "wait_for", **named,
                      "until": {"kind": "window_title", "contains": "never-shown", "timeout_ms": 3000}})
    answered, reply = side.recv()
    row = {"after_ms": round(answered - sent), "waited_ms": reply.get("waited_ms"),
           "looks": reply.get("looks"), "outside_ms": outside(sent, answered, reply),
           "outcome": outcome(reply), "reply": reply, "lines": side.stderr()}
    side.side.stdin.close()
    return row


def quits(rounds):
    order = ["baseline", "candidate", "candidate", "baseline"] * rounds
    for label, run in (("quits 0.8 s into the wait", quit_mid_wait),
                       ("quit before the wait, which names its listing", quit_before_wait)):
        rows = {"baseline": [], "candidate": []}
        for name in order[:2 * rounds]:
            rows[name].append(run(name))
        print("== Safari %s (window_title, 3 s)" % label)
        for name in rows:
            for row in rows[name]:
                print("%-9s %s" % (name, json.dumps(row)))
        verdict(rows)
    subprocess.run(["open", "-a", "Safari"], check=True)


def stalled(rounds):
    """Safari stopped 0.8 s into a watched 3 s wait, after the candidate has
    subscribed, and let run again once the reply is in."""
    ready("safari")
    navigate("safari", int(now_ms() + 3_600_000), "never-shown")
    time.sleep(1.0)
    sides = {name: Sidecar(path) for name, path in BUILDS.items()}

    def run(name, side):
        named = safari_listed({name: side})[name]
        sent = side.send({"action": "wait_for", **named,
                          "until": {"kind": "window_title", "contains": "never-shown",
                                    "timeout_ms": 3000}})
        time.sleep(0.8)
        with stopped("safari"):
            answered, reply = side.recv()
        time.sleep(0.5)
        return {"after_ms": round(answered - sent), "waited_ms": reply.get("waited_ms"),
                "looks": reply.get("looks"), "outside_ms": outside(sent, answered, reply),
                "outcome": outcome(reply), "lines": side.stderr()}
    _, rows = alternated(sides, rounds, run)
    print("== Safari stopped 0.8 s into a watched wait (window_title, 3 s)")
    for name in sides:
        for row in rows[name]:
            print("%-9s %s" % (name, json.dumps(row)))
    verdict(rows)


def busy(rounds):
    """TextEdit stopped 150 ms of every 200 for the whole step, never longer: its
    accessibility answers come late but come. The thread ends by itself after
    2,000 cycles at most and always leaves TextEdit running."""
    ready("textedit")
    target = pid_of("textedit")
    done = threading.Event()

    def cycle():
        try:
            for _ in range(2000):
                if done.is_set():
                    return
                os.kill(target, signal.SIGSTOP)
                time.sleep(0.15)
                os.kill(target, signal.SIGCONT)
                time.sleep(0.05)
        finally:
            os.kill(target, signal.SIGCONT)

    sides = {name: Sidecar(path) for name, path in BUILDS.items()}
    cycler = threading.Thread(target=cycle)
    cycler.start()
    try:
        for kind, until in (("title", {"kind": "window_title", "contains": "never-shown"}),
                            ("appears", {"kind": "appears", "role": "button", "name": "never-shown"})):
            def run(name, side):
                sent = side.send({"action": "wait_for", "until": dict(until, timeout_ms=2000)})
                answered, reply = side.recv()
                return {"wall": answered - sent, "waited_ms": reply.get("waited_ms", 0),
                        "looks": reply.get("looks", 0), "outside_ms": outside(sent, answered, reply),
                        "outcome": outcome(reply), "lines": side.stderr()}
            _, rows = alternated(sides, rounds, run)
            print("== busy TextEdit, %s, 2 s never met" % kind)
            for name in sides:
                answers = sorted({row["outcome"] for row in rows[name]})
                lines = sorted({line for row in rows[name] for line in row["lines"]})
                print("   %-9s median wall %.0f ms, waited_ms %.0f, looks %.0f; answers %s; stderr %s"
                      % (name, statistics.median(row["wall"] for row in rows[name]),
                         statistics.median(row["waited_ms"] for row in rows[name]),
                         statistics.median(row["looks"] for row in rows[name]), answers, lines))
            verdict(rows)
    finally:
        done.set()
        cycler.join()


def both(sides, named, until):
    """The same wait sent to both builds at once, each naming its own listing of
    Safari: what each answered, after how long, and its stderr."""
    sent = {name: side.send({"action": "wait_for", **named[name], "until": dict(until, timeout_ms=3000)})
            for name, side in sides.items()}
    rows = {}
    for name, side in sides.items():
        answered, reply = side.recv()
        rows[name] = [{"outside_ms": outside(sent[name], answered, reply)}]
        print("%-9s %-12s after %.0f ms, waited_ms %s, looks %s, outside_ms %s: %s  stderr: %s"
              % (name, until["kind"], answered - sent[name], reply.get("waited_ms"),
                 reply.get("looks"), rows[name][0]["outside_ms"], outcome(reply), side.stderr()))
    verdict(rows)


WATCHED = {"kind": "window_title", "contains": "never-shown"}
UNWATCHED = {"kind": "appears", "role": "button", "name": "never-shown"}


def refused():
    ready("safari")
    navigate("safari", int(now_ms() + 3_600_000), "never-shown")
    time.sleep(1.0)
    sides = {name: Sidecar(path) for name, path in BUILDS.items()}
    named = safari_listed(sides)
    input("Now withdraw the grant, then press return within 20 s: ")
    for until in (WATCHED, UNWATCHED):
        both(sides, named, until)


def unanswered():
    """Safari stopped by the bench for both builds' waits, never longer, and let
    run again on every way out."""
    ready("safari")
    navigate("safari", int(now_ms() + 3_600_000), "never-shown")
    time.sleep(1.0)
    sides = {name: Sidecar(path) for name, path in BUILDS.items()}
    named = safari_listed(sides)
    with stopped("safari"):
        for until in (WATCHED, UNWATCHED):
            both(sides, named, until)


def rounds_arg(at, default):
    return int(ARGS[at]) if len(ARGS) > at else default


if STEP == "latency":
    timed(ARGS[0], ARGS[1], rounds_arg(2, 40), one, "", "change-to-answer")
elif STEP == "held":
    timed(ARGS[0], ARGS[1], rounds_arg(2, 40), held_one, " (held before the wait)", "send-to-answer")
elif STEP == "quiet":
    quiet(ARGS[0], rounds_arg(1, 3), rounds_arg(2, 25))
elif STEP == "stop":
    stop(rounds_arg(0, 5))
elif STEP == "quit":
    quits(rounds_arg(0, 3))
elif STEP == "stalled":
    stalled(rounds_arg(0, 5))
elif STEP == "busy":
    busy(rounds_arg(0, 10))
elif STEP == "refused":
    refused()
elif STEP == "unanswered":
    unanswered()
else:
    sys.exit("steps: latency APP KIND [ROUNDS] | held APP KIND [ROUNDS] | quiet APP [ROUNDS] [SECONDS]"
             " | stop [ROUNDS] | quit [ROUNDS] | stalled [ROUNDS] | busy [ROUNDS] | refused | unanswered")
PYEOF
```

Every step below runs the bench through this shell function; define it once in the
terminal you run them from:

```sh
bench() { COMPUX_DISCLAIMED=1 python3 /tmp/waitbench.py /tmp/compux-baseline /tmp/compux-candidate "$@"; }
```

A step the bench stops in, by Ctrl-C, SIGTERM or SIGHUP, lets TextEdit or Safari run
again on its way out. If it is killed some other way, run `kill -CONT $(pgrep -x
TextEdit) $(pgrep -x Safari)`.

## 1. A dry pass: the handshake first, then every step twice

```sh
bench latency safari title 2
bench latency safari value 2
```

Both must run to their report: both builds said `"protocol_version": 13` (the script
asserts it), because this change moves no wire. A refusal on the first wait means the
terminal holds neither grant step 0 names, and nothing below is worth running until it
does.
`safari value` is here because Safari's field is served by its web content process
while the candidate registers `AXValueChanged` on it through an observer made for
Safari's own pid, and whether Safari takes that is not known until this runs: write
down its candidate schedule (`announced`, or `poll` and why). A refusal there is a
finding: write it down with its detail, leave the Safari `value` rows out, and go on,
since each kind is decided on its own (step 8).

Then every other step, two rounds each, so a step that cannot run on this Mac fails
here and not an hour into the timed runs:

```sh
for app in textedit safari chrome; do
  for kind in title value menu; do bench latency $app $kind 2; bench held $app $kind 2; done
done
bench stop 2; bench quit 2; bench stalled 2; bench busy 2; bench unanswered
```

`bench refused` is left out: it needs the grant taken away, which is step 7.

Last, the schedule itself, before any timed run:

```sh
bench quiet textedit 1 5
```

Required: every candidate wait, on every kind, 22 looks and `announced`. 21 is a build
that subscribed before its first look, not this one; 50 or 51 is a wait on the poll
(read its schedule and the line that put it there); 23 or 24 is TextEdit waking it. Run
it again on anything but 22, and do not go on to step 2 until a whole run reads 22. The
baseline is not gated: 48 to 51 is right, because its 100 ms sleeps run a little late.

## 2. Change to answer: nine rows

```sh
for app in textedit safari chrome; do
  for kind in title value menu; do bench latency $app $kind 40; done
done
```

Run steps 2 and 2b three times, an hour apart; a difference that does not hold across
the three runs is not one. Fill in, for each run:

| App | Kind | Build | valid / n | refused | p50 ms | p95 ms | max ms | looks | messages | announced / poll |
|---|---|---|---|---|---|---|---|---|---|---|
| TextEdit | window_title | baseline | | | | | | | | — |
| TextEdit | window_title | candidate | | | | | | | | |
| TextEdit | value | baseline | | | | | | | | — |
| TextEdit | value | candidate | | | | | | | | |
| TextEdit | menu_open | baseline | | | | | | | n/a | — |
| TextEdit | menu_open | candidate | | | | | | | n/a | |
| Safari | window_title | baseline | | | | | | | | — |
| Safari | window_title | candidate | | | | | | | | |
| Safari | value | baseline | | | | | | | | — |
| Safari | value | candidate | | | | | | | | |
| Safari | menu_open | baseline | | | | | | | n/a | — |
| Safari | menu_open | candidate | | | | | | | n/a | |
| Chrome | window_title | baseline | | | | | | | | — |
| Chrome | window_title | candidate | | | | | | | | |
| Chrome | value | baseline | | | | | | | | — |
| Chrome | value | candidate | | | | | | | | |
| Chrome | menu_open | baseline | | | | | | | n/a | — |
| Chrome | menu_open | candidate | | | | | | | n/a | |

Take the numbers from each build's `all` line, the refusals from its `invalid` line
(each with its detail, beside the table), and the announced / poll split from the
candidate's `announced` and `poll` lines, with the reason the bench prints for a poll
wait. The cold rows are written down beside the table, never averaged in. A row with
fewer than 30 valid waits for either build does not count in step 8: write down why.

Reading the rows:

* **What the change is measured from.** A browser row's change is the page's own timer;
  a TextEdit row's is the moment just before its AppleScript call, so it includes up to
  50 ms of Apple Event delivery, the same for both builds; a `menu_open` row's is the
  moment of the press, so it includes the time the application takes to open its menu,
  the same for both builds.
* **Expected on an announced kind:** the candidate's p50 about 25 ms below the
  baseline's, its p95 about the same or a little below, and about half the looks. A
  candidate row near 125 ms at p50 and 240 ms at p95 is a wait whose application took
  every name and did not post the change: write down which, because that is what this
  step exists to find out.
* **A candidate wait on the poll** is answered as the baseline answers, in one or two
  looks more: it parks to a fixed moment and takes a look at the deadline, where the
  baseline's 100 ms sleeps run a little late.
  Write down the reason line: `-25207` or `-25208` (the application does not post that
  notification), `-25202` (the control was gone), `-25204` (the application was busy).
* **A refusal** on any row is a finding, whichever build gave it: the setup is healthy,
  so nothing should refuse.
* **A `value` row whose waits are all invalid** for `the field was not listed once`
  means the page or the document did not show one field: fix the setup, not the
  numbers.

## 2b. A condition that already holds

```sh
for app in textedit safari chrome; do
  for kind in title value menu; do bench held $app $kind 40; done
done
```

Each wait is sent after its change is made, so its first look answers it. The bench
records the time from sending the wait to its answer and the messages per build, and
fills the same table as step 2 with `send-to-answer` in place of change-to-answer. A
wait its first look did not answer is invalid (`not held at its first look`).

Expected: both builds answer in one look, the candidate's waits are all `unsubscribed`
with no stderr line, its messages equal the baseline's (one look: 3 on `window_title`,
5 on `value`), and its send-to-answer is the baseline's within noise. The messages are
derived from `looks`, as in step 2, so that zero subscription messages is the code's
claim; what this row measures is that no time went to subscribing. These rows count
toward "slower" in step 8.

## 3. A quiet 25 seconds: looks, messages and CPU (no change)

```sh
for app in textedit safari chrome; do bench quiet $app; done
```

Each build waits 25 s, three times, alternated, for a title, a value and a menu that
never come, and the bench reads, around each wait, the CPU time the application used
(with its web content processes for a browser) and the CPU time the helper used. Write
down, per app, kind and build, the mean of `looks`, `extra_looks`, `messages`,
`app_cpu_ms` and `helper_cpu_ms`, the candidate's schedules, and any `error`: a refused
quiet wait is a finding.

Expected when the application posts nothing while it sits there: about 240 to 251 looks
for the baseline against 102 for the candidate on every kind (101 if the candidate's
timer ran 150 ms late over the 25 s); about 720 to 753 messages against 314 on
`window_title` and about 1200 to 1255 against 514 on `value`; less application CPU and
less helper CPU for the candidate. A candidate whose CPU is not below the baseline's on
a row where its looks are, write down too: it means the looks were not what the
application spent its time on.

**Idle wake-ups.** `extra_looks` is a wait's looks above its build's quiet schedule
(251 or 102). An idle wake-up costs the candidate two looks, the one it brings and the
one 100 ms after it; since the tick then counts from the first of the two, each wake-up
adds one to two looks to the count. Write down the mean `extra_looks` per app, kind and
build. A negative one is timer lateness, not a fault: the baseline's 100 ms sleeps run a
little late, so its count sits about 10 below 251, and a candidate can lose one look the
same way. `value` is asked for on the
application as well as on the control: a `value` row with many more extra looks than the
`window_title` row on the same app is the application announcing values of controls the
wait does not read. Whether the application's registration stays is decided from these
rows, not before.

## 4. Stop during a watched wait

`bench stop`

Each build waits on Safari's title, five times, alternated, and 0.7 s in the bench
pauses the helper, then resumes it; by then every candidate wait has looked once and
subscribed. Expected: every wait answers `refused: cancelled: …`, and the time from the
pause to the reply is within one 25 ms slice plus the removal of the candidate's four
names, which an idle Safari answers in a few ms and the candidate never spends more
than 100 ms on. A candidate answer more than 100 ms after the baseline's fails the
check.

## 5. Safari quits or stops during a wait

`bench quit`

Two rows, each six waits alternating the builds, on `window_title` for 3 s; the bench
reopens Safari before each wait and at the end:

* **Safari quits 0.8 s into the wait.** Expected: the candidate answers what the
  baseline answers (the same `outcome`), both after about 3 s, and the bench's
  `outside_ms` verdict passes. On its stderr, nothing, or one `… removal not answered in
  time (AXError -25204) …` line: an application that has gone answers its first removal
  `-25202`, which ends removing without a word, or `-25204`, which ends it with that
  line. A `removal refused` line fails the check.
* **Safari quit before the wait**, which names the listing it made of Safari's page
  before the quit. The candidate's first look meets a dead pid, and so does its
  `AXObserverCreate`. Expected: the candidate answers what the baseline answers, and
  the `outside_ms` verdict passes. A candidate that refuses (`refused:
  ax_action_failed: …`) where the baseline answers otherwise is a finding to report,
  since the watch changed what a wait answers. The likely remedy is to read an
  `AXObserverCreate` failure on a pid no longer running as not taken, which would put
  the wait on the poll. Write down both answers whatever they are.

`bench stalled`

Each build waits 3 s on Safari's title, five times, alternated, the wait naming a
listing of Safari's page; 0.8 s in, after the candidate has subscribed, the bench stops
Safari, and lets it run again once the reply is in. Each look on the stopped Safari
waits out its 1 s timeout, so the baseline answers after about 3.8 to 3.9 s and the
candidate after about 3.95 s; that difference is mostly its removals, and the wall times
are not the check. Expected: both builds answer the same `outcome`, and the `outside_ms`
verdict passes. Its removals meet a stopped Safari, so one `… removal not answered in
time (AXError -25204) …` line per wait, or none, is accepted; `removal refused` fails.

A candidate that answers otherwise than the baseline in any row here fails the check,
because the watch must not change what a wait answers.

## 6. Adding and removing on a busy application

`bench busy`

For the whole step TextEdit is stopped 150 ms of every 200, never longer, so its
accessibility answers come late but within the 250 ms each message may take. Each build
waits 2 s, ten times, alternated, for a title that never comes, then for a button that
never appears. The bench prints per build the median wall time, `waited_ms` and looks,
the answers, the stderr lines and the `outside_ms` verdict.

Removing is read from `outside_ms` (step 0), not from the wall times: their medians move
with where each look fell among TextEdit's stops, which is noise. Adding is not
measured: the candidate subscribes after its first look and inside its `waited_ms`,
which counts from that look, so both builds report about 2,000 ms, and the reply carries
nothing that says how long subscribing took. A `subscribe_ms` field on the `wait_for`
reply would; this change adds no wire, so that is left as an option.

Expected: both builds answer `not met`; the `outside_ms` verdict passes, since removing
takes at most 100 ms, after which the candidate writes `removals spent their 100 ms
before …`, or a removal TextEdit did not answer in time writes `… removal not answered
in time (AXError -25204) …`, either allowed in this step; a `not taken (AXError -25204)`
line when a name met the stop and waited past its timeout, which puts that wait on the
poll, where it takes one or two looks more than the baseline; the `appears` rows alike
for both builds, since `appears` subscribes to nothing.

## 7. Broken against busy: refused or on the poll

Both runs point Safari at the page with no change ahead and start both builds; each
lists Safari's page while Safari is in front, and every wait names that listing, so it
reads Safari and not the terminal you work in. Each build then gets, at the same time
as the other, a `window_title` wait of 3 s, which subscribes, and then an `appears`
wait, which does not. The bench prints each wait's `waited_ms`, looks and `outside_ms`,
and the `outside_ms` verdict for each pair that both builds answered without refusing.

`bench refused`, a broken system: before you start it, open the pane the terminal's
grant came from (step 0), System Settings, Privacy & Security, then Accessibility or
System & App Protection Override, so that the 20 s only has to cover one switch, any
password prompt and the return; every wait names Safari, so one switch is enough. When
the bench asks, switch off whichever grant the terminal holds: its row in Accessibility,
or under the Override Safari's row or Bypass System Protections. Then press return
within 20 s. On the `window_title` wait the candidate must answer right after its first
look, `refused: ax_action_failed: …`, the detail naming where it failed
(`AXObserverCreate`, or `AXTitleChanged`, the first name it asks for) and the AXError:
`-25211` for a withdrawn Accessibility row. Under the Override no code is known yet:
write down what each build answers, and whether the candidate refused or went on the
poll. Write down what the baseline answers in its 3 s. Switch that grant back on.

`bench unanswered`, a busy application: the bench stops Safari itself for both builds'
waits and lets it run again on every way out. Each look on the stopped Safari waits
out its 1 s timeout, so both builds answer the `window_title` wait after 3 to 4 s, and
the candidate about 250 ms after the baseline: its one add waits out its own timeout,
inside its `waited_ms`. On the `window_title` wait the candidate must answer what the
baseline answers, the `outside_ms` verdict must pass, and its stderr must carry `pid …:
AXTitleChanged on the application not taken (AXError -25204): this wait looks at the
poll`. A refusal here fails the check: a busy application is not a broken system.

In both runs the `appears` wait subscribes to nothing, so the candidate must answer it
as the baseline does: the same answer, a passing `outside_ms` verdict, and no stderr
line.

## 8. The decision (proposed, owner to confirm)

Each kind is decided on its own: `window_title`, `value` and `menu_open` each ship
watched or stay on the poll. A kind that does not ship comes off the announced list
(`Condition::announced` in `semantic.rs`), which puts its waits back on the poll and
changes nothing else. Read on the `all` lines of steps 2 and 2b:

* **A row counts** only with at least 30 valid waits per build in that run.
* **A kind ships** when, on every app where its candidate waits were announced, the
  candidate's p50 is at least 10 ms below the baseline's in all three runs, at least one
  app's waits were announced, and none of that kind's rows is slower.
* **A slower row** is one, in step 2 or 2b, on any app, announced or not, whose
  candidate p50 is more than 15 ms above the baseline's, or whose p95 is more than 30 ms
  above, in each of the three runs.

Steps 4 to 7 are pass or fail: a failure there is a defect to fix before shipping,
whatever the rows say. The looks, messages and CPU of step 3 are written down beside
the decision.

The result names the pane the terminal's grant came from (step 0): whether the
accessibility API, its notifications included, behaves the same under System & App
Protection Override as under Accessibility is unverified, so a result holds for the
pane it was measured under.

**Left for the owner:** when a kind's latency ties within those margins, neither 10 ms
faster nor slower, may step 3's looks, messages and CPU carry the decision?

## 9. What this check still cannot prove

* **Every application and toolkit.** TextEdit, Safari and Chrome are three. Which
  notifications an application takes and posts, and for which changes, is its own;
  until a toolkit has rows from step 2 its waits are only known to be correct, not
  known to be faster.
* **That nothing is left subscribed.** No outside tool here can see an observer's
  registrations in another application. The unit tests prove a removal for every name
  taken on every way out of a wait, and that releasing the observer ends what a busy
  application did not let it remove; this check only shows that the waits end in time.
* **How long subscribing takes**, and how many messages any wait sent: the reply says
  neither (steps 6 and 0).
* **A state that comes and goes.** A state nothing announces that lasts 100 to 250 ms
  can fall between two of the candidate's looks; the bench's changes stay, so it never
  sees that. A condition that stays held is never missed.
* **A window's description and a late menu.** A window with no title is labelled by its
  description, which no notification announces, so it is found by the tick, at worst
  250 ms late. Under a binding, a menu that becomes the bound window's (opens inside it,
  or names it as its `AXWindow`) only after the look its `AXMenuOpened` brought is found
  by a later look: the one 100 ms after that look, or the next one when it becomes the
  window's later still. No row here has a titleless window or a binding.
