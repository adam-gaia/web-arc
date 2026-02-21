default:
    @just --list

gen-bindings:
    TS_RS_EXPORT_DIR="${PWD}/bindings" cargo ltest --package web-arc-model

build-extension: gen-bindings
    tsc --project tsconfig.json

    # Typescript generates modules so we pretend it isn't a module (firefox extension doesnt like modules)
    find ./dist -type f -exec sed --in-place '/Object.defineProperty(exports, "__esModule", { value: true });/d' {} +

    cp ./extension/popup.html ./dist/
    cp ./manifest.json ./dist/
    cp -r ./extension/icons ./dist/extension/

build: build-extension
    cargo lbuild

run: build
    RUST_LOG=debug cargo lrun

fmt:
    treefmt
