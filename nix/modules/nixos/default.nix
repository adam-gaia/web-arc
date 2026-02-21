{
  config,
  lib,
  ...
}: let
  cfg = config.services.web-arc;
  cliArgs = lib.cli.toGNUCommandLine {} {
    dist-dir = cfg.distDir;
    host = cfg.host;
    port = cfg.port;
  };
in {
  options.services.web-arc = {
    enable = lib.mkEnableOption "web-arc";

    package = lib.mkOption {
      type = lib.types.package;
      description = "The web-arc package to use.";
    };

    host = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1";
      description = "The host address to bind to.";
    };

    port = lib.mkOption {
      type = lib.types.port;
      default = 8080;
      description = "The port to listen on.";
    };

    # TODO: once we figure out why 'flake' input wont work we can get ride of this option
    distDir = lib.mkOption {
      type = lib.types.path;
      description = "Dist dir to serve";
    };

    debug = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Enable debug logging via RUST_LOG=debug.";
    };
  };

  config = lib.mkIf cfg.enable {
    systemd.services.web-arc = {
      description = "web-arc";
      wantedBy = ["multi-user.target"];
      after = ["network.target"];

      environment =
        {
          XDG_CONFIG_HOME = "/var/lib/web-arc";
          XDG_DATA_HOME = "/var/lib/web-arc";
        }
        // lib.optionalAttrs cfg.debug {
          RUST_LOG = "debug";
        };

      serviceConfig = {
        ExecStart = lib.escapeShellArgs ([
            (lib.getExe cfg.package)
          ]
          ++ cliArgs); # TODO: same issue with flake input from ${flake.packages.${pkgs.system}.frontend}"
        Restart = "on-failure";
        RestartSec = 5;
        DynamicUser = true;
        StateDirectory = "web-arc";
      };
    };
  };
}
