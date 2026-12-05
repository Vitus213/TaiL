# Home Manager 模块：tailctl 采集器 + ActivityWatch 服务器（aw-server-rust）。
# 采集器依赖 niri 会话环境（NIRI_SOCKET、WAYLAND_DISPLAY），随 niri.service 启停。
{ lib, flake }:
{
  config,
  pkgs,
  ...
}:
let
  cfg = config.services.tailctl;
in
{
  options.services.tailctl = {
    enable = lib.mkEnableOption "tailctl niri time tracker";

    package = lib.mkOption {
      type = lib.types.package;
      default = flake.packages.${pkgs.system}.default;
      defaultText = lib.literalExpression "tailctl.packages.\${pkgs.system}.default";
      description = "The tailctl package to use.";
    };

    server.enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Run aw-server-rust through services.activitywatch.";
    };

    server.url = lib.mkOption {
      type = lib.types.str;
      default = "http://127.0.0.1:5600";
      description = "ActivityWatch REST API base URL.";
    };

    idleSeconds = lib.mkOption {
      type = lib.types.ints.positive;
      default = 180;
      description = "Seconds without input before the session counts as AFK.";
    };

    hostname = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "Bucket hostname; null uses the system hostname.";
    };

    extraOptions = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [
        "--host"
        "apollo"
      ];
      description = "Extra arguments appended to tailctl watch.";
    };

    web.enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Run the local TaiL Rust-WASM web dashboard service (`tailctl serve`).";
    };

    web.listen = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1:5678";
      description = "Listen address for the local TaiL web dashboard.";
    };

    web.magpieHost = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = "j1900";
      description = "SSH host (or `local`) providing Magpie usage.jsonl for token metrics; null disables.";
    };
  };

  config = lib.mkIf cfg.enable {
    services.activitywatch = lib.mkIf cfg.server.enable {
      enable = true;
      package = pkgs.aw-server-rust;
    };

    home.packages = [ cfg.package ];

    systemd.user.services.tailctl = {
      Unit = {
        Description = "tailctl niri time tracker (ActivityWatch watcher)";
        Documentation = "https://github.com/Vitus213/TaiL";
        BindsTo = [ "niri.service" ];
        After = [ "niri.service" ] ++ lib.optional cfg.server.enable "activitywatch.service";
        ConditionEnvironment = [
          "NIRI_SOCKET"
          "WAYLAND_DISPLAY"
        ];
        # niri 重启或采集器反复失败时不烧掉启动配额（键属于 [Unit]，放在 [Service] 会被忽略）。
        StartLimitIntervalSec = 0;
      };

      Service = {
        ExecStart = lib.concatStringsSep " " (
          [
            (lib.getExe cfg.package)
            "watch"
            "--server"
            cfg.server.url
            "--idle"
            (toString cfg.idleSeconds)
          ]
          ++ lib.optionals (cfg.hostname != null) [
            "--host"
            cfg.hostname
          ]
          ++ cfg.extraOptions
        );
        Restart = "on-failure";
        RestartSec = 2;
        LockPersonality = true;
        NoNewPrivileges = true;
        RestrictNamespaces = true;
        RestrictAddressFamilies = [
          "AF_UNIX"
          "AF_INET"
          "AF_INET6"
        ];
      };

      Install.WantedBy = [ "niri.service" ];
    };

    systemd.user.services.tailctl-web = lib.mkIf cfg.web.enable {
      Unit = {
        Description = "tailctl local web dashboard (Rust-WASM)";
        Documentation = "https://github.com/Vitus213/TaiL";
        After = [ "network.target" ] ++ lib.optional cfg.server.enable "activitywatch.service";
        StartLimitIntervalSec = 0;
      };

      Service = {
        ExecStart = lib.concatStringsSep " " (
          [
            (lib.getExe cfg.package)
            "serve"
            "--listen"
            cfg.web.listen
            "--server"
            cfg.server.url
          ]
          ++ lib.optionals (cfg.hostname != null) [
            "--host"
            cfg.hostname
          ]
          ++ lib.optionals (cfg.web.magpieHost != null) [
            "--magpie-host"
            cfg.web.magpieHost
          ]
        );
        Environment = lib.optionals (cfg.web.magpieHost == null) [
          "TAILCTL_MAGPIE_DISABLE=1"
        ];
        Restart = "on-failure";
        RestartSec = 2;
        NoNewPrivileges = true;
      };

      Install.WantedBy = [ "default.target" ];
    };
  };
}
