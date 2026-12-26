# Tablet access (iPad, iPhone, any browser)

> **In testing.** Tablet access is an early look, not a finished feature. It has been tried on a real iPad only
> briefly, so expect rough edges in how the Pencil, touch and the on-screen keyboard behave. Please
> [open an issue](https://github.com/jackharvest/shapecraft/issues/new/choose) for anything that feels wrong.

ShapeCraft can serve itself to a browser on your network, so you can model on an iPad with an Apple Pencil while
your projects stay on your computer. Safari on iPad comes first; Chrome and other Chromium browsers work too. Nothing
is installed on the tablet, and nothing leaves your network.

## Turning it on

1. On the computer: **Preferences ▸ Tablet ▸ Serve ShapeCraft to browsers**.
2. On the iPad: scan the QR code with the Camera, or type the address shown under it into Safari.
3. For full screen, like an app: **Share ▸ Add to Home Screen**, then open ShapeCraft from the Home Screen.
   In Safari itself, the **Full Screen** button at the bottom does the same on iPad.

**Reachable From** chooses between the whole network and this computer only. The address carries a pairing key
(`?k=…`). A browser that has opened it once remembers the key. **New Pairing Key** turns away every device paired
before.

The tablet gets its own copy of ShapeCraft, running on the computer, with the same projects folder and preferences.
Close the tab or let the iPad sleep and the copy keeps going: open it again and you're where you left off.

## Pencil, fingers, keyboard

**Help ▸ Pen and Touch Guide…** shows most of this inside the app, each move in a small moving picture with its steps. It
is also behind the **?** button, in Search Commands and at the end of Home ▸ Get Started. It stays open beside your work,
so you can try each thing right away; a tap on a picture stops it and lets it go on.

| Input | What it does |
| --- | --- |
| Apple Pencil | The pointer: tap, drag, draw. Edges, sketch curves and snap points reach about twice as far as for a mouse, and a small wobble during a tap still counts as a tap. On iPads with Pencil hover, holding the tip above the glass lights up what a tap would pick, and what's lit holds on until the tip moves well away, so the tap picks it. |
| Pencil, tap twice | The whole body (one tap takes the face or edge under it). The two taps may land a little apart. |
| Pencil, drag on nothing | Area Selection, as with a mouse: drag right for what's fully inside the box, left for what it crosses. The Pencil never moves the view (fingers do). |
| Pencil, hold | In the 3D view, a wheel of actions opens around the tip, for what is under it (else for what is picked, or the running tool). Slide to one and lift to run it, or lift at once and tap one. **More** at the bottom is the right-click menu, **Undo** is on the left. A tap off the wheel, or in its middle, closes it. On an arrow or another handle no wheel opens. Preferences ▸ Tablet ▸ Pen turns the wheel off. |
| Pencil, hold on a picked spline | In a sketch, with no tool or a drawing tool on: tap the curve, then hold the Pencil on it. It gets a point there, which is picked, so Delete takes it away again. With no tool on, drag the point afterwards to shape the curve; with one on, hold between its points, as the Pencil draws on from them. A control-point spline keeps its shape and gets one more control point. (With a mouse: right-click the curve ▸ New Spline Point.) |
| Pencil, drag a dot beside a spline's point | In a sketch, with no tool or a drawing tool on: tap a fit-point spline (all its handles show) or one of its points (only that point's). Drag a dot to choose which way the curve goes through the point and how strongly; the other side mirrors it. Purple handles follow the curve, green ones were set and stay as they are when points move. Undo takes a handle back. The corner button under a point between the ends breaks the curve in two there; a closed curve opens there and can have a corner. The mouse does the same with no tool on. |
| Pencil, hold, then drag | Slid out past the wheel, it is a drag from where the Pencil rested: Area Selection (also over a body or face), or a line with a sketch tool on. |
| Pencil, hold, then lift | Off the 3D view, or with the wheel turned off: the right-click menu of what is under it: an item, a History step, a project card (Preferences ▸ Tablet ▸ Pen turns this off). A stylus with a button can use that too. |
| Pencil with Shift, Ctrl or Alt held | Turns, pans or zooms the view, dragging or hovering over it. |
| Pencil in a sketch | **Sketch** arms Line at once: draw straight onto the floor grid or a face. The shape follows the stroke while you draw it: one that bends is an arc along it, one that goes round and closes is a circle where it was drawn, and lifting the pen keeps what's shown (Preferences ▸ Tablet ▸ Pen turns either off). Once the pen rests on a line it stays a line, so steering a line never bends it. A quick back and forth while drawing switches the line to an arc that sets off the way the stroke did, and another switches back. |
| Pencil, a stroke with any drawing tool | A whole shape, finished when the Pencil lifts. The tool stays on for the next one, and one Undo takes one stroke back. **Line, Rectangle, Circle, Polygon**: from where the stroke starts to where it ends. **Arc**: bends as the stroke does. **Spline**: a curve from one point to the next; a stroke from either end of a curve gives it one point more, and one that ends at its other end closes it. **Rectangle 3 Points**: two sides with a corner between them. **Slot**: along its middle, then sharply out to its side. **Circle 3 Points**: a bend through three points, or three taps. **Ellipse**: one axis from the center; the other gets half as long. A stroke of nearly no length draws nothing, Escape or Undo with the Pencil still down drops it, and nothing follows the Pencil above the glass; only a point that a stroke would start from lights up. Translate, too, moves its items only while the Pencil is on the glass. |
| Pencil, a tap with a drawing tool on | Draws nothing. It picks the point or curve under it, with its handles and buttons, or lets go of it on an empty spot. |
| Pen on a Windows computer (Surface Pen) | Draws like the Pencil. The other end erases sketch curves and the side button undoes; Preferences ▸ Tablet gives each something else to do (Side Button: Undo, Right-click, Erase while it's held, Nothing. Back of the Pen: Erase, Undo, Draw, Nothing). |
| Pen's side button, pressed twice quickly | Opens Search Commands at the pen; twice again closes it. Preferences ▸ Tablet ▸ Pressed Twice makes it the wheel of actions, a right-click, Undo, Redo, Zoom to Fit or nothing. Unless it is nothing, a single press that undoes waits a third of a second to see whether a second one follows. |
| Pencil on a value pill | Opens a number pad beside it (digits, minus, backspace, ✓). |
| Fingers in the 3D view | Move the view only: fingers never pick, draw or drag handles (the Pencil does). |
| One finger, tap | Press a button. In the 3D view: nothing. |
| One finger, double tap | In the 3D view: zoom to the face under it. |
| One finger, drag | In the 3D view: turn the view, even with a sketch tool on (an unfinished shape stays where the Pencil left it). Over lists: scroll. |
| One finger, hold | Over a panel: right-click (context menu). In the 3D view: nothing. |
| Two fingers | In the 3D view: pan and pinch to zoom. Square to a face, turning them turns the view a quarter that way. Over lists: scroll. |
| Three-finger swipe | Left: undo. Right: redo. The on-screen Undo and Redo buttons sit at the bottom of the tool column. On a Windows touch screen the system keeps three fingers for switching apps until **Settings ▸ Bluetooth & devices ▸ Touch ▸ Three- and four-finger touch gestures** is off. |
| Palm on the glass while drawing | Ignored. |
| Magic Keyboard / any keyboard | Every shortcut, ⌘ included. Typing a number while a tool runs works as on the computer. |
| On-screen keyboard | When ShapeCraft wants text, a keyboard button appears at the bottom right. iOS opens its keyboard only from a tap, so the button is there for that tap. |
| Trackpad | Two-finger scroll turns the view, pinch zooms, as on a Mac trackpad. |
| Mouse | A USB-C or Bluetooth mouse works too: click picks and draws, right-click opens more options. |

## Files

- **Import**, **Insert ▸ Image**, decals, materials and environments open a sheet: **Choose…** picks from Files,
  Photos or iCloud Drive, and the file is sent to the computer.
- **Export**, **Screenshot** and drawing exports come back as a **Download** button, to save in Files.
- **Export ▸ Slicer** gives you the 3MF to download and open in your slicer's app.

## Without a window (server, VM, container)

```sh
shapecraft --serve 8780                 # every network interface, port 8780
shapecraft --serve 127.0.0.1:8780       # this machine only (behind your own reverse proxy)
SHAPECRAFT_KEY=yourkey shapecraft --serve --projects /srv/shapecraft
```

It prints the address with the key. No display is needed. Without a GPU, ShapeCraft draws on the processor (Mesa's
llvmpipe or lavapipe), which works but is slower.

## How it works

The tablet's copy runs offscreen on the computer with its own GPU device, drawn at the tablet's own pixel density.
Only the parts of the screen that change are sent, as JPEG while things move and then again as lossless PNG once the
picture is still, so text and edges end up exact. Input goes back over a WebSocket. The page is one small HTML file
built into the app, with no web framework and no app download.

## Good to know

- The connection is plain HTTP on your network, protected by the pairing key. Don't open the port to the internet.
  If you need to reach it from outside, use a VPN, or a reverse proxy with HTTPS.
- Each device gets its own copy of ShapeCraft (up to four at once), so an iPad and a phone don't get in each
  other's way. Opening it in a second tab on the same device moves it there; the first tab says so and waits with a
  **Use Here** button instead of taking it back.
- The computer and the tablet can both open projects. Don't edit the *same* project on both at once: each saves its
  own copy over the other.
- Until a pen is used, a red "Apple Pencil may not be connected" note sits under the project title for a few
  seconds (and again when a finger taps the model). Tap it for what a stylus needs, or **Use a Mouse** instead.
- The first time, the tablet asks how you'll work (Apple Pencil, or a mouse or trackpad with the keyboard; fingers always move the view) and shows the
  controls for it. Projects open with History hidden and the Items column at its narrowest, for room to model.
- The project title is a pill at the top with a ⋯ menu (Import, Export to, Help, Settings). The Items list has
  finger-sized rows, and Rename, Delete and More… along its bottom act on what's selected. One tap opens a project.
- Phones are landscape only: held upright, the page asks you to turn the phone sideways. Tablets work both ways.
- The layout is the desktop's. An iPad shows it at full size. Smaller screens (an iPad in portrait, a phone) see it
  scaled down to fit.
