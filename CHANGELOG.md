# Changelog

## [Unreleased]

## [0.0.7] - 2026-12-12

### Licence

- PixelIt is distributed under the Apache 2.0 licence. The `LICENSE` and `NOTICE` files are in the repository, in the installer and in the portable build, and the About window names the licence.

### Local video

- A new Built-in source in the Video mode and in the AI video step makes a clip on this computer without ComfyUI. The engine is stable-diffusion.cpp: the CUDA build for NVIDIA cards with 6 GB of memory or more, Vulkan for other cards, and the processor build where there is no card.
- The Prepare local video button shows the whole download size and installs the engine, FFmpeg and the Wan 2.2 (5B) GGUF kit as one job.
- Kits for the built-in source in the Model kits section: Wan 2.2 (5B) GGUF (8 GB of video memory or more, Apache 2.0), LTX-2.3 Distilled GGUF (a clip with sound, 12 GB or more) and MiniMax H3 (FL2VA) (a clip with sound up to 15 seconds long, about 35 GB on the disk, for cards with 24 GB). The card of a kit shows the video memory it needs, warns when the video card has less, and leads to the licence of the model.
- The Video form with the ComfyUI source and no template offers to install the Wan 2.2 kit with one button. The models are downloaded, the templates are added to the library and the form takes them at once.
- The Kits folder, in the Model kits section and beside the install button of the video form, sets where the models of kits are downloaded. PixelIt sorts the files into subfolders named as ComfyUI names them and adds those subfolders to the model folders itself, so ComfyUI and the built-in engine find the files without more setup. Kits that are already downloaded stay where they are. The card of a kit shows its folder and a Show in Explorer button.
- Before a clip is made through ComfyUI, PixelIt starts the installed ComfyUI itself and waits for its answer. A ComfyUI started from PixelIt is started again when the model folders changed after its start.
- A new component, FFmpeg 6.1.1, continues, joins and enhances clips. It is a separate program under the GPL licence; PixelIt downloads it on request and runs it as an outside tool.

### Continuation and storyboard

- A Continue button on a clip in the studio, in the clip dialog and in the history. The storyboard of the clip opens at once as a timeline: the pieces that exist stand on it, and at the end, in a dashed frame, the piece that is about to be made. The form shows the frame the new piece starts from and asks What happens next in a field of its own; the text of the piece before stands under it and can be taken as a start. The source and the settings come from the piece before. After the generation the pieces are joined into a new clip of the history, and the pieces stay.
- The storyboard under the player is a timeline: a piece is as wide as it lasts and carries its number and length, and the length of the whole clip stands under the timeline. The Scene text is added to the prompt of every new piece, and a piece has a text of its own. A piece picked on the timeline plays in the player; it can be regenerated from the same first frame, moved and removed. A clip from the history or from a file can be added, and Next piece continues the last one.
- Frames: the kept part of a piece is set with a bar whose edges are dragged, and the player shows the frame under the edge. The start and the end are also set by the frame the player stands at, or in seconds. The next piece starts from the last frame that is kept, and the frame in the form follows the cut.
- Transitions: a joint picked on the timeline takes a cut, a dissolve, a fade through black, a slide or a wipe, from 0.1 to 3 seconds long. A transition lies over the end of the piece before it and shows in the clip after Build.
- When the piece before a joint has changed, the joint is highlighted on the timeline, and the next piece is marked as having a joint that is out of date and offers Regenerate from the new joint.
- Build writes the final clip into the history. The join always starts from the original pieces, so the clip is encoded once. Storyboard clips in the history have a button that opens their strip.
- Above the timeline, Whole clip plays the storyboard as one: when the joined clip is up to date it plays that clip, otherwise the pieces play one after another as a draft (transitions look like cuts). The row shows the position, Built or Changed since it was built — draft preview with a Build button beside it, and a playhead runs along the piece that is playing. From here to the end starts from the chosen piece; under the player stands Whole clip · piece 2 of 4 or Piece 2. Opening a storyboard starts in whole-clip mode; picking a piece edits it, and Whole clip returns in one press.
- The look of a continuation is held by the last frame and the story by the text. After four or five continuations the colours and the detail may drift, and the strip says so.

### Studio tray and actions

- Beside the preview in Create, Edit and Video stands a tray of what was made since the program was opened. It runs under the preview as a horizontal strip. A click shows that result, the buttons work on it, and a fresh generation highlights all its pictures; the Making… tile returns to the progress. Clips that stand in a storyboard carry a mark. Ctrl+Tab and Ctrl+Shift+Tab switch while the generation tab is open. A file opened from the history with Edit, Continue or Storyboard stands in the tray as well.
- When no generator is chosen yet, the Create and Edit forms stay on the screen: the generator is chosen in the list on the form, and what it still needs (engine, model, key, consent) is prepared there without leaving for Models & AI first. A generator set on that page reaches the form at once.
- Actions on a result in the studio, in the history and in the viewer are compact icon buttons with tooltips; related ones (improve, enlarge, refine) sit behind one menu.

### Enhancing clips

- An Enhance button on a clip with two switches: Sharpness ×2 and Smoothness ×2. The better clip is saved as a new file, the source stays, and the sound is carried over.
- The built-in sharpness enlarges every frame with the Real-ESRGAN model and works without ComfyUI.
- A Video Enhance kit for ComfyUI: SeedVR2 3B for sharpness with the frames kept alike and RIFE 4.26 for smoothness. Smoothness works through this kit. With both switches on, sharpness comes first and smoothness after it.
- The model search and the model folders now include Frame interpolation with the `frame_interpolation` folder, and ComfyUI templates have an Enhance task.

### Studio

- A third mode, Video, beside Create and Edit. The task is chosen in the form: From text, From a picture or From a clip. The list of sources holds the ones that do the chosen task: ComfyUI with a video template, Kling 4.0, Luma Ray 3.2 and Runway Gen-4.5. The form offers the lengths, shapes and resolutions the chosen source takes. The prompt starts with a text for the task, and you can replace it with your own.
- The key of a video service is entered in the form and kept in the credential manager of the system. The same confirmation of an outside service applies as for pictures. The wait for a clip ends when the service reports no progress for 20 minutes.
- From a clip changes a finished clip by a prompt: through Luma (a clip up to 18 seconds long) or through your own ComfyUI template with a video input.
- Clips are kept in the same history and play in the studio and in the history. A clip has Show in Explorer, Save as…, Edit, Frame to the editor and delete. Repeat and More like this open the Video mode with the same task and source, and Edit opens the From a clip task with that file.
- Trimming a clip needs no model: the clip dialog takes a start and an end, and the part is saved as a new MP4 by the system. The source clip stays.
- Frame to the editor opens the frame the player stands at in the picture editor.
- The References field takes up to four pictures. Ideogram and an outside OpenAI-compatible service receive them with the prompt, and ComfyUI does when the template has fields for them. The other generators draw as before and tell that the references were left out.
- Under the ComfyUI generator you choose a template: the built-in graph or one from the library. A template sets its own sampler, VAE and LoRA, so that group is hidden with it.
- A ComfyUI error is shown as a short sentence: which node stopped, which file is missing and which folder it belongs to. The full log stays in the details of the error and can be copied. A model without a text encoder gets its own message that suggests choosing a CLIP.

### Editor

- The editor keeps up to 12 pictures open. A strip to the left of the canvas shows each one: a thumbnail of its current look, the file name, a dot on a picture with steps that were not exported, and a close button. Each picture has its own steps, undo history, selected step and brush, and switching keeps them. Opening a file that is already in the strip switches to it.
- The question about changes that were not exported is asked when a picture is closed in the strip. In a full strip the place is freed by the picture without such steps that was left longest. When every picture has steps that were not exported, the editor asks which one to close.
- Ctrl+Tab and Ctrl+Shift+Tab, and also Ctrl+PageDown and Ctrl+PageUp, show the next and the previous picture of the strip.
- A new AI video step makes a clip from the finished picture or from the text alone. The step is always the last one and runs once the picture is saved: on export, in recipes and in a batch. The clip goes to the history of the studio.
- AI edit and AI detail steps have references and a choice of a ComfyUI template.
- In the sampler group, beside the VAE, you can choose a separate text encoder (CLIP) and its family. An empty field takes the CLIP of the checkpoint, as before.

### Models and AI

- A library of ComfyUI templates. You add a file saved with Workflow → Export (API). PixelIt finds the prompt, the negative prompt, the picture, the references, the size, the seed, the steps, the CFG, the model, the length and the frame rate in it and shows what it found for you to confirm. Before a run the file names of the template are checked against the server. The earlier setting with a path to a workflow still works and is listed as a template from a file.
- A new generator, Ideogram 4.6: a cloud service used with your key. It takes references and edits by a mask.
- The Model kits section installs model files and the ComfyUI templates for them with one button: Ideogram 4.6 for local generation and editing (ComfyUI 0.48 or newer is needed) and Wan 2.2 (5B) for video from a text and from a picture. A kit whose files the author gives after you accept the terms leads to the model page.
- The model search and the model folders now include text encoders (CLIP), diffusion models and CLIP Vision.

## [0.0.6] - 2026-12-02

### Editor

- Export and Save as keep the AI edit and the AI detail the editor has shown. The picture is placed on the full file. The generator is asked again only when that picture is not remembered, and a file that is too large to paint again is reported instead of being written unchanged.
- A brush button in the header of an edit, inpaint or background-removal step turns the existing brush on and off, including while the step is folded.
- On an AI detail step the brush and its size sit in the area group. That group starts open while the brush is on.
- An AI detail step can enlarge with a chosen upscaler before it paints detail. The built-in choice is Real-ESRGAN, with no file to pick. Leaving enlargement off keeps the size and runs no upscaler.
- A folded sampler, VAE, LoRA and embedding group on an AI detail step shows that the generator's own defaults are in use.
- An AI edit or AI detail step shows a mark beside its generator: running, starting or stopped. Starting and stopping are the same actions as in the studio, for the copy PixelIt installed.
- A studio enlargement uses the server that answers. A Forge upscaler whose server is silent runs the same file on ComfyUI, and the other way around. When the upscaler still does not answer, the picture already generated is kept.
- An AI detail step folds the prompt, the painted area, the pass strength, the sampler and the upscaler into groups. The groups stay closed until opened, and the current value stays beside the title. The generator and its model stay in view.
- An AI detail step and the studio can run an upscaler at the original size. The model restores detail and the picture is fitted back. A checkbox asks the generator afterwards. In the studio the button is Improve quality. Enlargement by 2 or 4 still offers that checkbox, on when you pick that size.

### Studio

- The picture being edited is shown at the preview size, up to 2048 pixels, instead of a 640-pixel thumbnail.

### Models and AI

- A prompt field can translate its text into English when you leave it or start a generation. The local model is M2M100, downloaded next to the other local models, and it runs on the processor. The assistant can translate instead. Text that is already in Latin letters is left as it is, and the typed text can be restored. The earlier small OPUS model is no longer used.
- The text of a task, including an error, is shown in full. An error can be copied.
- Open model page opens the address in the browser.
- The prompt checkbox is labelled as translating the prompt. A local translation whose vocabulary file lists broken merges still runs.
- The main window opens at the size and place it had last time.
- A download that is already running is not started again by another click.
- A model that the site gives only to a signed-in visitor shows a short explanation and a button that opens the model page. A saved CivitAI key is sent with the download.

## [0.0.5] - 2026-11-29

### Applications

- On a Mac, installing ComfyUI also builds the Python environment the archive expects, and signs it, so Start reaches the program instead of stopping during the first log lines.
- A copy installed by PixelIt is labelled “Installed by PixelIt”.
- Forge is not offered on a Mac. That build does not exist for macOS.
- Downloads no longer use the Mac system TLS stack. That stack rejects the ComfyUI archive host, so an install stopped before any file arrived.
- Installing ComfyUI or Forge fills model folders that are still empty and creates them beside the program. Folders that already have a path are left as they are.
- Delete on a program card is the last button, separated from install, start and stop.
- On a Mac, Install downloads the ComfyUI standalone environment — the program and its Python — and Start runs that Python on `main.py`. The Comfy Desktop disk image is only the desktop application; a folder that contains it and no ComfyUI asks for a new install instead of reporting a damaged archive.
- The buttons on a program card and in its log are icons with tooltips. Delete opens a warning on the card that names the folder before the files are removed.

### Models and AI

- An external service can be picked from a list of common ones. That fills in its address, and any other address can still be typed.

### Studio

- The weight of a LoRA or an embedding keeps its own field beside the remove button. On a narrow row the weight and the button move to the next line together.

## [0.0.4] - 2026-11-28

### Applications

- On a Mac, Start runs ComfyUI as a local service. The disk image is unpacked and the program's own Python runs `main.py`, as on Windows.
- Install asks for a folder. Files already in that folder are removed only after a confirmation that names the path.
- Delete stops the program, asks for confirmation, and removes the folder and its log.
- ComfyUI and Forge can be installed, started and stopped from Models and AI. A folder you already have, including one from Stability Matrix, is used as it is.
- Checkpoints, LoRA and the other model folders are shared. ComfyUI receives all of them. The built-in generator lists checkpoints from those folders.
- ComfyUI and Forge installed from this page can check for a newer release of that program. PixelIt's own updater is unchanged.
- Models can be searched on CivitAI, CivArchive, Hugging Face and OpenModelDB and downloaded into the matching folder.
- A ComfyUI Desktop data folder brings in the program itself, its model folders and the port it last used.
- The studio can enlarge ×2 or ×4 as part of a generation. When the enlargement model is missing, the Enlarge buttons offer to install it instead of staying grey.
- A model download in a search card shows the bar, the share and the time left; Download becomes Cancel for that time.
- The start log folds, scrolls and follows new lines. It can be copied, cleared and shown as a file. Each start begins the log again; the one before it stays beside it as `.prev.log`.
- The search for local servers also finds ComfyUI Desktop and Fooocus, on whichever port they took. Fooocus is listed as found; it is not a generator yet.
- Enlargement can use the built-in model, an ONNX file from the upscaler folders, or a model a running ComfyUI or Forge reports. By default the generator then paints detail back in; Fast skips that pass.
- An upscaler on OpenModelDB that has an ONNX file is marked as working without ComfyUI, and that file can be the one downloaded.
- Painting detail through ComfyUI sends the frame fields its tiled encoder now requires.
- A model card shows the folder a download will use, and the full path once the file is there. A download that fails stays explained on the card.
- ComfyUI model lists are also read in the form its newer nodes answer in, so an upscaler of a running ComfyUI can be chosen.
- Show file opens the folder with the file even when the saved path held a forward slash; model folders are written with the system's separators.

### Studio

- ComfyUI and Forge take a sampler, a scheduler and LoRA files with a strength each; ComfyUI also takes a separate VAE. The running generator gives the lists; the choice is remembered for the model and written into the history. With nothing chosen, a generation runs as before.
- A result and the picture dialog show the picture at the resolution of the screen. Before, it was a thumbnail of up to 640 px stretched over the column, so the picture looked softer than its file.
- Add detail, on a result and in the picture dialog: the generator goes over the picture once more and paints in fine detail, at the same size. The strength is the one in the upscale settings.
- The picture dialog takes the whole window: the wheel zooms the picture and a drag moves it. The before and after curtain is labelled, its halves lie exactly over each other, and it is shown right on the result after adding detail, upscaling or an edit.
- A corner of the form shows whether ComfyUI or Forge on this computer answers; an installed program can be started and stopped right there. Once it has started, the model lists refresh on their own.
- The history is shown grouped by request, as a grid or as a list; the view is remembered. The prompt can be copied with a button in every view.
- ComfyUI understands a prompt written for Forge: an embedding named by its file is passed as `embedding:name`, and `BREAK` splits the prompt into pieces that are encoded separately. Before, ComfyUI read both as plain words.
- Embeddings are chosen where the sampler, the VAE and LoRA files are: each has a weight and a side, the prompt or the negative prompt. The chosen ones are written into the request by themselves, in the form the generator reads; an embedding the text already names is not added twice.
- The negative prompt after the styles is shown with the final prompt and in the picture dialog.
- The final prompt and the picture dialog show the chosen embeddings and LoRA files: an embedding in the form the generator reads, a LoRA file as `<lora:name:weight>`. This is the display only; a generation is sent what it was sent before.
- A style of your own is saved under any name. A name without Latin letters, such as one in Russian or Japanese, or a name that matches a built-in style was refused with "A built-in style cannot be changed or removed".

### Editor

- A new AI detail step: the generator goes over the picture or over a painted area and paints in fine detail, and what the picture shows stays. On saving, the file is painted at its full size instead of being stretched from the reduced preview. For a generated picture the prompt is taken from the file itself.
- The prompt of the AI detail step can be left empty. An empty field sends the generator `highly detailed, sharp focus, intricate details`; a text of your own describes the picture and takes the place of that line.
- The AI detail step takes a negative prompt, steps and prompt adherence, and for ComfyUI and Forge a sampler, a scheduler, a VAE, LoRA files and embeddings. As in the studio fills in what the studio remembers for the model. Empty fields come from the settings. The AI edit step is unchanged.
- A large picture is encoded and decoded in tiles by ComfyUI during an edit or a detail pass too, so it fits the video memory.

### macOS

- A version tag also builds disk images `PixelIt_<version>_MacOS_Silicon.dmg` and `PixelIt_<version>_MacOS_Intel.dmg`, with the model worker inside the app. The image is signed locally (ad-hoc), so Gatekeeper asks before the first open; notarization can be switched on later with Apple secrets.
- Local ONNX models use Core ML on Apple Silicon. PDFium, HEIC (via `sips`), screen capture (with Screen Recording permission), undo of replaced files, hardware detection, Metal stable-diffusion.cpp, Finder open/reopen, the menu bar Quit path, Command shortcuts and Keychain texts work on Mac. The Explorer context menu stays on Windows. Intel Macs hide components that have no build for that CPU.
- Installed copies under Applications can update themselves; `latest.json` lists Windows and both Mac architectures.
- Pictures open. Thumbnails, the viewer and the editor load them from `pixelit://localhost`.
- A damaged JPEG handed to the RAW decoder is refused at once, instead of being read forever.
- The Windows installer and uninstaller carry the application icon.

## [0.0.3] - 2026-11-25

### Studio

- The generator and its model are chosen in the studio and remembered. The same choice is the default for the rest of the program; an "AI edit" step can override it.
- One request makes 1 to 4 pictures. The shape is chosen with buttons, and the size, steps and CFG are remembered for each model.
- "Improve prompt" asks the assistant model to rewrite the text. "Restore" brings the previous text back.
- Styles add text to the prompt and to what to avoid. Built-in styles can be duplicated; your own can be created, changed, imported and exported as Fooocus JSON.
- "Edit" changes a whole picture or the area painted with the brush, and can extend the canvas so the generator paints past the edges. The original picture is put back outside that area.
- While a picture is generated, the tile shows the step and, when the generator sends one, a preview.
- Each result can make more variants, a similar picture, an edit, or a ×2 / ×4 enlargement with the local upscale model.
- The history lists every generated picture, with search, favourites, a large view and a before-and-after wipe. Several can be saved to a folder or moved to the recycle bin.
- A PNG can carry the prompt in the text block other tools read. Dropping such a file on the studio fills the form. The switch is on by default.

### Editor

- Exporting an "AI edit" that is already shown no longer asks to send the picture outside: the result is taken from the cache, and the agreement given for the preview is reused.

### Dependencies

- `tungstenite` (MIT or Apache-2.0) is used for the ComfyUI progress connection. If it cannot connect, generation continues without the live preview.

## [0.0.2] - 2026-11-25

### Images from the web

- A new page, "From the web". By link: a Pinterest pin (a short `pin.it` link too), any web page or an image itself. An image behind a direct link is downloaded at once; for a page PixelIt shows the images found on it, the main one first and already selected. No account is needed.
- Search in the Openverse and Wikimedia Commons catalogues: freely licensed images, each shown with its author and license. No key is needed; the text of the query goes to the chosen catalogue only.
- The selection can be downloaded, downloaded and opened in the editor, or downloaded and added to the batch. A download runs as a job with progress and cancel.
- A link pasted with Ctrl+V outside input fields opens this page with the address filled in.
- The settings have a "Download folder"; until it is chosen, files are saved into the `downloads` folder in the PixelIt data.
- The history keeps the source address of every downloaded file, and its author and license when they are known; a download can be undone.
- The assistant and MCP agents have two new tools, `find_web_images` and `download_web_image`. They work only with the permission to download from the web and inside the allowed folders; addresses of this computer and of the local network are closed to agents.

### Editor

- A new step, "AI edit": the connected generator changes the whole picture or the area painted with the brush by your description. It has a strength setting and an "Another variant" button; the export uses the same result the editor shows.
- Background removal: the brush marks the areas to keep.
- Steps with a brush have "Run" and "Change the area" buttons: the step starts once the area is marked.
- The "Brush size" slider is always in sight, and the hint under it names the button that turns the brush on. The outline of the brush shows under the pointer; the [ and ] keys change the size too.
- An indicator over the picture shows that it is being processed; the error of a step stays on screen with a "Try again" button.
- Object removal: a model that does not start on the graphics card moves to the processor by itself.

### Models and AI

- The key of a server is saved as soon as it is pasted and before the list of models is asked for.
- When outside services are switched off, PixelIt offers to allow them right from the request; without a key it tells where to enter one.
- Studio: for an outside service the sizes are chosen by shape (1:1, 3:2, 2:3, 16:9, 9:16). When the service refuses a size, the nearest allowed one is asked for.

### Updates

- PixelIt asks whether to install a new version: "Update", "Later" or "Skip this version". Nothing is downloaded without consent.

### Dependencies

- The `zip` library is updated to a version without known vulnerabilities; the unmaintained `chrono` is no longer a direct dependency.

## [0.0.1] - 2026-11-24

### Viewer and import

- Folder view with thumbnails, sorting and a filter; size, format, bit depth and metadata of every image.
- Opening by drag and drop, from a dialog, from the clipboard, from Explorer and from launch arguments.
- Formats: JPEG, PNG, WebP, AVIF, JPEG XL, HEIC, TIFF, GIF, BMP, ICO, RAW, SVG, PDF, PSD.

### Editor

- A non-destructive stack of steps: resize, crop, rotate, flip, adjustments, filters, watermarks, annotations.
- Before and after comparison, undo and redo, file size estimate and format comparison before saving.
- Background removal, upscaling, object removal and face restoration with local models.

### Batch processing

- A queue of files and folders with parallel processing, pause, cancel and the remaining time.
- Recipes: built-in and your own, import and export as a single file.
- Target file size, quality chosen by visual similarity, automatic choice of the best format.
- Watch folders: new images are processed with the chosen recipe.
- A journal with undo: created files go to the Recycle Bin, replaced files come back.

### Tools

- Icon sets, social media covers, responsive web sets with ready HTML.
- Collage, PDF from images, animated GIF, WebP and APNG.
- Search for identical and similar images.
- Screen capture by a hotkey.

### Models and AI

- Component manager: models are downloaded on request and verified by checksum.
- Image generation through ComfyUI, Forge, the built-in stable-diffusion.cpp or an external service with your key.
- Descriptions, alt text, tags, file names and text recognition through a model that understands images.
- An assistant with PixelIt tools and external MCP servers.
- External services are off by default; PixelIt asks before it sends an image.

### Command line and MCP

- `PixelIt.exe` runs commands from the console: recipes, batch, conversion.
- `PixelIt.exe mcp` works as an MCP server for Cursor, Claude Desktop and other clients.

### Windows

- Tray icon, autostart, file associations, an item in the Explorer context menu.
- Automatic update of the installed version with signature verification; stable and beta channels.
- A portable version and an interface in 11 languages.
