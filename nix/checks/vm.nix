{
  pkgs,
  flake,
  ...
}:
pkgs.testers.nixosTest {
  name = "pictureframe";

  nodes.server = {pkgs, ...}: {
    imports = [flake.nixosModules.default];

    services.web-arc = {
      enable = true;
      # TODO: once we figure out the missing flake argument thing we can use default values for package and distDir
      package = flake.packages.${pkgs.system}.default;
      distDir = flake.packages.${pkgs.system}.frontend;
      debug = true;
    };
  };

  testScript = ''
    server.wait_for_unit("web-arc.service")
    server.wait_for_open_port(8080)
    server.succeed("curl --fail http://localhost:8080/")
  '';
}
