{
  flake.modules.nixos.libvirt = { lib, ... }: {
    programs.virt-manager.enable = true;
    users.groups.libvirtd.members = [ "sprrw" ];
    virtualisation.libvirtd.enable = true;
    virtualisation.spiceUSBRedirection.enable = true;

    systemd.services.virtchd.path = lib.mkForce [ ]; # cloud-hypervisor is insecure so dont load it
  };
}
