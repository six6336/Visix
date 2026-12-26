# Contributing to Visix

Problems and suggestions go to [Issues](https://github.com/six6336/Visix/issues), in English or Turkish. Please do not take
problems of Visix or Visix Hustler to the projects they are based on.

## Sending a change

1. Fork the repository and make a branch from `visix-vram`.
2. Change one subject. Which folder is what, and the rules for shaders, texts, options and credits, are in
   [AGENTS.md](AGENTS.md); they are the same for people.
3. Build and test it. [README.md](README.md) has the build, with one command and by hand. Tests need no game:

   ```powershell
   cargo test --workspace
   ```

   Run it in the root for Visix, and in `hustler` and `hustler\native` for Visix Hustler.
4. Open a pull request to `visix-vram` and say what you tested: tests only, or in the game, and on which graphics card.

## What cannot be taken

- Game files, or anything made from them (`render.pack`, caches, saves), and links to copies of the game.
- Built programs and libraries (`.exe`, `.dll`), or code taken out of them.
- Speed gained by a worse picture or a lower resolution, unless it is an option that is off by default.

What you send is licensed under **GPL-3.0-or-later**, like the rest. Your name goes into [CREDITS.md](CREDITS.md) as you
want it written.
