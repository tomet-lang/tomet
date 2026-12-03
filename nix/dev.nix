{
  pkgs,
  mkShell,
  fenix,
  tomet,
  tools,
  ...
}:
let
  rustToolchain = fenix.combine [
    (fenix.stable.withComponents [
      "cargo"
      "clippy"
      "rustc"
      "rust-src"
      "rustfmt"
      "rust-analyzer"
    ])
  ];
in
mkShell rec {
  buildInputs = with pkgs; [
    #= Develop
    tomet
    tools
    pagefind
    just
    deno
    #== Build
    pkg-config
    #== CMake
    cmake
    ninja
    #== Rust
    rustToolchain
    cargo-edit
    cargo-outdated
    cargo-nextest
    #== Tree-sitter @dir(crates/tree-sitter-tomet)
    tree-sitter # for running things by hand; regenerate with `just gen-treesitter`, which pins 0.26.12 -- this nixpkgs version writes different files
    #== Node: `npx tree-sitter-cli` in `just gen-treesitter`
    nodejs
  ];

  PKG_CONFIG_PATH = "${pkgs.openssl.dev}/lib/pkgconfig";

  shellHook = ''
    echo "🦀📚 Rust Tomet"
  '';
}
