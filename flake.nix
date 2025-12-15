{
  description = "TODO";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

    blueprint = {
      url = "github:numtide/blueprint";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    crane.url = "github:ipetkov/crane";

    advisory-db = {
      url = "github:rustsec/advisory-db";
      flake = false;
    };

    treefmt-nix = {
      url = "github:numtide/treefmt-nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    pre-commit-hooks = {
      url = "github:cachix/git-hooks.nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    flake-ci = {
      url = "github:adam-gaia/flake-ci";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    authors = {
      url = "github:adam-gaia/authors";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    toml-path = {
      url = "github:adam-gaia/toml-path";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    checklints = {
      url = "github:adam-gaia/checklints";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = inputs:
    inputs.blueprint {
      inherit inputs;
      prefix = "nix";
    };
}
