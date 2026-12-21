// 部品を 1 つずつ書き出す入口。例: openscad -D 'part="shell"' -o shell.stl scene.scad
include <parts.scad>
part = "all";
module show(n) if (part == n || part == "all") children();
show("shell") shell();
show("floor") floor_plate();
show("boards") boards();
show("glass") glass();
show("screen") screen();
show("dispback") display_back();
show("black") { jacks(); black_parts(); }
show("metal") { metal(); nuts(); }
show("cooler") cooler();
show("knobs") knobs();
show("button") button_cap();
show("pwrpin") power_pin();
show("clampa") clamp(0, 0);
show("clampb") clamp(0, 1);
show("clampc") clamp(1, 0);
show("clampd") clamp(1, 1);
show("dsi") dsi_cable();
show("usbcap") usb_cap();
show("collar") pot_collar();
show("shafts") shafts();
show("shaftscut") shafts(pot_cut);
show("caps") caps();
show("midi") midi_plug();
show("usbcable") usb_cable();
show("plugs") plugs();
show("nano") nano_board();
show("velcro") velcro();
show("choco") choco_body();
show("chocosw") choco_sw();
show("chocoled") choco_led();
show("tuner") tuner_body();
show("tunersw") tuner_sw();
show("tunerscreen") tuner_screen();
