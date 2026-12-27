{ options, ... }:

{
  networking.hostName = "vertfx";

  # NetworkManager が静的名（/etc/hostname）や DHCP 応答でカーネルのホスト名を上書きするのを防ぐ
  networking.networkmanager.settings.main.hostname-mode = "none";

  # mDNS で <ホスト名>.local と標準の DNS-SD サービス（_http._tcp）を公開する。
  # hostName を空にしてカーネルのホスト名（vertfx-hostname-init / vertfx-hostname-sync が反映）へ追従させる。
  # 5353/udp の応答範囲は同じサブネット内だけに絞らない。
  services.avahi = {
    enable = true;
    nssmdns4 = true;
    openFirewall = true;
    extraServiceFiles = {
      vertfx = ''
        <?xml version="1.0" standalone='no'?><!--*-nxml-*-->
        <!DOCTYPE service-group SYSTEM "avahi-service.dtd">
        <service-group>
          <name replace-wildcards="yes">%h</name>
          <service>
            <type>_http._tcp</type>
            <port>8787</port>
            <txt-record>path=/</txt-record>
            <txt-record>app=vertfx</txt-record>
          </service>
        </service-group>
      '';
    };
  }
  // (
    if options.services.avahi ? settings then
      {
        settings = {
          server.host-name = "";
          publish = {
            disable-publishing = false;
            publish-addresses = true;
            publish-domain = true;
          };
        };
      }
    else
      {
        hostName = "";
        publish = {
          enable = true;
          addresses = true;
          domain = true;
        };
      }
  );
}
