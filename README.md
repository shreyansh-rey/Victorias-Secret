# Victorias Secret
If you have found this repository somehow and are thinking of making use of this tool to ease your own development process, make sure to backup your files before doing so.
Saves you a ton of headache and me a ton of responsibility. This one was made as I encountered specific issues or frustrations while developing 'Navodaya', so it might have a few quirks here and there. If you find them, let me know!
Here's a full feature list now:
## Hub & Launching
- **Playsets & Direct Launch:** Create playsets and launch Victoria 3 straight into them.
- **Auto-Detection:** Automatically picks up mods sitting in your mod folder. If one doesn't show up, you can just load it with the **Open Existing Mod** button.
- **Quick Mod Setup:** **Create Mod** lets you spin up a new mod with metadata, tags, and replace paths in a few clicks.

## Map Editor
- **Multiple Overlays:** Toggle between States, Provinces, Countries, and Strategic Regions.
- **Fast Border Painting:**
  - `Ctrl + Left Click` transfers an entire state to the selected country.
  - `Alt + Left Click` transfers individual provinces to create or edit split states (and in State view, moves provinces between states).
  - Runs automated cleanup on state transfers so you aren't left chasing down orphaned leftovers.
- **Right-Click Shortcuts:** Right-clicking a state on the map lets you jump straight to its Pops, Localization, Owners, or Strategic Region files, create a new state, or edit provinces.

## Inspector Panel
- **States:** View and edit the census breakdown (cultures & religions), and toggle owners for split states.
- **Countries:** View census data and Journal Entries; edit Primary Cultures, Starting Laws, and Starting Ruler.
- **Strategic Regions:** See every state in the region, add or remove states on the fly, or open the region's definition file directly.

## Hierarchy & File Management
- **Three-in-One Sidebar:** Switch between **Directories** (mod and base game files side by side), **Game** (parsed mod and base game content in one place), and **Assets** (image assets from both).
- **No More Manual Folder Trees:** Right-clicking any base game file or folder gives you a **Copy to mod** option that recreates the exact directory structure for you.
- **Standard File Ops:** Right-click inside your mod hierarchy to create new folders, `.txt` scripts, or `.yml` localization files, plus copy, paste, rename, delete, or open the folder in Windows Explorer.

## Code Editor & Dev Tools
- **Built-in Script Editor:** Edit `.txt` and `.yml` files with code completion and deep cross-file validation (with an **Errors** tab to flag missing references, bad syntax, and a few more I think).
- **Split View:** Open the Map and Code Editor side by side for live feedback while editing map-related script files.
- **Embedded Terminal & Logs:** Built-in terminal for running Git commands right inside your mod folder, alongside a **Game Output** tab that shows all errors that you caused runtime.

## What's Not Here (Yet / Ever)
- **Selective Undo (Planned):** Working on a full change log that lets you safely undo a single past edit (e.g., reverting change #43 while you're on change #192) without rolling back everything after it. Until that's in, seriously use Git or keep backups.
- **Built-in Province Image Editor (Planned):** Edit your province map directly inside the app without bouncing out to an external image editor. Haven't had use of this yet myself but I reckon I soon might want to, so it'll be here in a bit.
- **3D Map & Splines (Not Planned):** You'll still need the game's `-mapeditor` for 3D terrain, splines, and hub placement.
