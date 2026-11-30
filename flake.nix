{
  description = "Helianthus (helia): a typst-flavored compiler for linked notes";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  # Rust with the wasm32-unknown-unknown standard library (nixpkgs' rustc has
  # only the host target), for crates/helia-wasm: the browser playground.
  inputs.rust-overlay = {
    url = "github:oxalica/rust-overlay";
    inputs.nixpkgs.follows = "nixpkgs";
  };
  # crane: builds the third-party crates as a derivation of their own, so a
  # change to helia recompiles only the workspace.
  inputs.crane.url = "github:ipetkov/crane";

  outputs = { self, nixpkgs, rust-overlay, crane }:
    let
      # x86_64-darwin is gone from nixpkgs unstable (26.11).
      systems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      # LaTeX for the @base/latex extern (latex + dvisvgm), with the packages
      # TeX-heavy notes (diagrams, proof trees) need beyond scheme-medium.
      mkTex = pkgs: pkgs.texliveMedium.withPackages (ps: with ps; [
        standalone preview tikz-cd spath3 quiver mathpartir stmaryrd scalerel txfonts mathtools
      ]);

      # Tools helia shells out to at build time: captures (git, jj), widget
      # bundling (esbuild), and the base library's graphviz extern.
      runtimeTools = pkgs: with pkgs; [ git jujutsu esbuild graphviz ];

      # Toolchains that compile code to WebAssembly at build time: the
      # `c-wasm` runner of @base/runner (base/bin/c-to-wasm) uses
      # `zig cc -target wasm32-wasi` (zig bundles clang, wasm-ld and
      # wasi-libc). Extend this list for other wasm targets.
      wasmTools = pkgs: with pkgs; [ zig ];

      # crates/helia-wasm (the helia front end in the browser, demos/build.sh wasm):
      # stable Rust with the wasm32-unknown-unknown std, and binaryen's
      # wasm-opt. Listed before devPackages in the `wasm` shell so its cargo
      # and rustc shadow the host-only ones.
      rustWasm = pkgs: [
        ((rust-overlay.lib.mkRustBin { } pkgs).stable.latest.default.override {
          targets = [ "wasm32-unknown-unknown" ];
        })
        pkgs.binaryen
      ];

      # gcc only on Linux: on Darwin it would shadow the stdenv's clang as
      # `cc`, and rustc linking through it pulls in libgcc's unwinder, which
      # can't unwind Rust frames, so every panic aborts ("failed to initiate
      # panic, error 5") and `cargo test` dies at the first failing test.
      devPackages = pkgs: with pkgs; [ cargo rustc clippy rustfmt rust-analyzer pkg-config typst nodejs emacs-nox ]
        ++ lib.optional stdenv.hostPlatform.isLinux gcc
        ++ runtimeTools pkgs ++ wasmTools pkgs;

      # On Darwin `nix develop` sets TMPDIR=/tmp/nix-shell.*, but /tmp is a
      # symlink to /private/tmp and FSEvents and getcwd report the resolved
      # path, so the file watchers miss events under temp dirs and socket
      # paths compare unequal. Resolve it once for the whole shell.
      shellHook = ''
        if [ "$(uname)" = Darwin ] && [ -n "''${TMPDIR:-}" ]; then
          export TMPDIR="$(cd "$TMPDIR" && pwd -P)"
        fi
      '';

      heliaVersion = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;

      # What the Rust build reads: the workspace, and the base theme and
      # widget files the crates embed with `include_str!`. Nothing else in the
      # repository (the rest of base/, the Emacs client, docs, fixtures)
      # reaches the compiler, so changing it does not rebuild the binary.
      rustSrc = pkgs: pkgs.lib.cleanSourceWith {
        name = "helia-rust-src";
        src = ./.;
        filter = path: type:
          let
            rel = pkgs.lib.removePrefix (toString ./. + "/") (toString path);
            under = dir: rel == dir || pkgs.lib.hasPrefix (dir + "/") rel;
          in rel == "Cargo.toml" || rel == "Cargo.lock" || rel == "base"
             || under "crates" || under "base/theme" || under "base/widgets";
      };

      # The `helia` binary alone. `buildDepsOnly` compiles the third-party
      # crates and is rebuilt only when Cargo.lock (or the toolchain) changes;
      # the workspace is compiled on top of it.
      heliaBin = pkgs:
        let
          craneLib = crane.mkLib pkgs;
          common = {
            pname = "helia";
            version = heliaVersion;
            src = rustSrc pkgs;
            strictDeps = true;
            cargoExtraArgs = "--locked -p helia-cli";
            # The test suite needs git, jj, node, emacs and writable fixture
            # copies; run it with `nix develop -c cargo test --workspace`.
            doCheck = false;
          };
        in craneLib.buildPackage (common // { cargoArtifacts = craneLib.buildDepsOnly common; });

      # helia as installed: the binary with the base library, the Emacs
      # client and the licenses beside it. Each comes into the store by
      # itself, so a change to the base library or the Emacs client
      # reassembles this in seconds without compiling anything.
      mkHelia = pkgs: pkgs.runCommand "helia-${heliaVersion}" {
        pname = "helia";
        version = heliaVersion;
        nativeBuildInputs = [ pkgs.makeWrapper ];
        meta = {
          description = "A typst-flavored zettelkasten compiler in the lineage of Forester";
          license = pkgs.lib.licenses.bsd0;
          mainProgram = "helia";
        };
      } ''
        # Copied, not linked: helia finds the base library relative to its
        # own executable.
        install -Dm755 ${heliaBin pkgs}/bin/helia $out/bin/helia

        # The base library ships next to the binary; helia finds it at
        # ../share/helia/base relative to the executable.
        mkdir -p $out/share/helia
        cp -r ${./base} $out/share/helia/base
        chmod -R u+w $out/share/helia/base
        patchShebangs $out/share/helia/base/bin

        # The Emacs client (helia-mode and its modules), found by editors
        # at ../share/emacs/site-lisp from the binary.
        install -Dm644 ${./clients/emacs}/*.el -t $out/share/emacs/site-lisp

        # License of helia and the notices of third-party code, fonts and
        # data compiled into the binary (THIRD-PARTY-NOTICES.md).
        install -Dm644 ${./LICENSE} $out/share/doc/helia/LICENSE
        install -Dm644 ${./THIRD-PARTY-NOTICES.md} $out/share/doc/helia/THIRD-PARTY-NOTICES.md
        cp -r ${./third-party} $out/share/doc/helia/third-party

        wrapProgram $out/bin/helia \
          --suffix PATH : ${pkgs.lib.makeBinPath (runtimeTools pkgs)} \
          --set-default HELIA_ESBUILD ${pkgs.esbuild}/bin/esbuild

        # Keep the compiled third-party crates alive with this package.
        # Nothing refers to them at run time, so a store GC would delete
        # them and the next build would compile every dependency again.
        mkdir -p $out/nix-support
        echo ${(heliaBin pkgs).cargoArtifacts} > $out/nix-support/helia-build-cache
      '';

      # scripts/forester-convert: the Forester (.tree) converter, a separate
      # GPL-3.0-or-later program (it contains code derived from Forester).
      # Not part of the helia package; it uses the 0BSD crates helia-core and
      # helia-texmath by path.
      mkForesterConvert = pkgs: pkgs.rustPlatform.buildRustPackage {
        pname = "forester-convert";
        version = (builtins.fromTOML (builtins.readFile ./scripts/forester-convert/Cargo.toml)).package.version;

        src = pkgs.lib.cleanSourceWith {
          src = ./.;
          filter = path: type:
            let rel = pkgs.lib.removePrefix (toString ./. + "/") (toString path);
            in rel == "Cargo.toml"
               || rel == "crates" || pkgs.lib.hasPrefix "crates/" rel
               || rel == "scripts" || (pkgs.lib.hasPrefix "scripts/forester-convert" rel
                                       && !pkgs.lib.hasPrefix "scripts/forester-convert/target" rel);
        };

        cargoRoot = "scripts/forester-convert";
        buildAndTestSubdir = "scripts/forester-convert";
        cargoLock.lockFile = ./scripts/forester-convert/Cargo.lock;
        # Run the tests with `cargo test` in scripts/forester-convert.
        doCheck = false;

        postInstall = ''
          install -Dm644 scripts/forester-convert/LICENSE scripts/forester-convert/README.md \
            -t $out/share/doc/forester-convert
        '';

        meta = {
          description = "Convert a Forester forest (.tree) into a Helianthus project (.hel)";
          license = pkgs.lib.licenses.gpl3Plus;
          mainProgram = "forester-convert";
        };
      };

      emacsPackage = pkgs: pkgs.emacsPackages.trivialBuild {
        pname = "helia-mode";
        version = "0.1.0";
        src = ./clients/emacs;
        packageRequires = [ ];
      };
    in
    {
      packages = forAll (pkgs: rec {
        helia = mkHelia pkgs;
        default = helia;
        # The compiled binary alone (no base library beside it).
        helia-bin = heliaBin pkgs;
        # `nix build .#helia-with-tex`: helia with LaTeX and KaTeX on PATH, for latex and
        # katex islands (what `nix develop .#tex` adds), so it builds such projects anywhere.
        helia-with-tex = pkgs.symlinkJoin {
          name = "helia-with-tex";
          paths = [ helia ];
          nativeBuildInputs = [ pkgs.makeWrapper ];
          postBuild = ''
            wrapProgram $out/bin/helia --suffix PATH : ${pkgs.lib.makeBinPath [ (mkTex pkgs) pkgs.katex ]}
          '';
        };
        emacs-helia = emacsPackage pkgs;
        tex = mkTex pkgs;
        # `nix run .#forester-convert -- SRC DST`: the Forester converter
        # (GPL-3.0-or-later, separate from helia).
        forester-convert = mkForesterConvert pkgs;
      });

      apps = forAll (pkgs: rec {
        helia = { type = "app"; program = "${self.packages.${pkgs.system}.helia}/bin/helia"; };
        default = helia;
      });

      overlays.default = final: prev: {
        helia = mkHelia final;
        emacsPackages = prev.emacsPackages // { helia-mode = emacsPackage final; };
      };

      devShells = forAll (pkgs: {
        default = pkgs.mkShell { packages = devPackages pkgs; inherit shellHook; };
        # `nix develop .#tex`: the default shell plus LaTeX and KaTeX, for building
        # projects with `latex` and `katex` islands (`helia build` caches the SVGs in the store).
        tex = pkgs.mkShell { packages = devPackages pkgs ++ [ (mkTex pkgs) pkgs.katex ]; inherit shellHook; };
        # `nix develop .#wasm`: the wasm toolchains (zig is also in the default
        # shell), plus Rust for wasm32-unknown-unknown and wasm-opt
        # (`nix develop .#wasm -c demos/build.sh wasm`).
        wasm = pkgs.mkShell { packages = rustWasm pkgs ++ devPackages pkgs ++ wasmTools pkgs; inherit shellHook; };
      });

      # `nix flake check`: what CI runs. The workspace's third-party crates are
      # built once (`buildDepsOnly`) and shared by clippy, the tests and the
      # benches, so a cached store recompiles only the workspace.
      checks = forAll (pkgs:
        let
          craneLib = crane.mkLib pkgs;
          # The tests read fixtures, the base library, the manual and the
          # Emacs client, so they get the whole repository.
          src = pkgs.lib.cleanSource ./.;
          common = {
            pname = "helia-workspace";
            version = heliaVersion;
            inherit src;
            strictDeps = true;
            CARGO_PROFILE = "dev";
            cargoExtraArgs = "--locked --workspace";
          };
          cargoArtifacts = craneLib.buildDepsOnly common;
        in
        {
          helia = self.packages.${pkgs.system}.helia;
          emacs-helia = self.packages.${pkgs.system}.emacs-helia;

          clippy = craneLib.cargoClippy (common // {
            inherit cargoArtifacts;
            cargoClippyExtraArgs = "-- -D warnings";
          });

          fmt = craneLib.cargoFmt { pname = "helia-workspace"; version = heliaVersion; inherit src; };

          benches = craneLib.mkCargoDerivation (common // {
            inherit cargoArtifacts;
            buildPhaseCargoCommand = "cargo bench --locked --workspace --no-run";
            installPhaseCommand = "mkdir -p $out";
          });

          # Tools the tests shell out to; agda and LaTeX are left out, and the
          # tests that need them skip.
          tests = craneLib.cargoTest (common // {
            inherit cargoArtifacts;
            cargoTestExtraArgs = "--no-fail-fast";
            nativeCheckInputs = runtimeTools pkgs ++ wasmTools pkgs
              ++ (with pkgs; [ typst nodejs emacs-nox ]);
            # The dependency build leaves a dummy `fake-extern`, which the
            # tests would take for the real one.
            preCheck = ''
              export HOME="$TMPDIR/home" HELIA_NO_TIMING=1
              mkdir -p "$HOME"
              ${shellHook}
              # The Linux sandbox has no /usr/bin/env.
              patchShebangs base/bin crates/helia-testing/scripts
              cargo build --profile dev --locked -p helia-testing --bin fake-extern
            '';
          });
        });

      formatter = forAll (pkgs: pkgs.nixfmt-rfc-style);
    };
}
