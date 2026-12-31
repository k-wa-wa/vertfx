// 部品を 1 つずつ書き出す入口。例: openscad -D 'part="shell"' -o shell.stl scene.scad
// 色は見分けるためのもので、STL には入らない。ブラウザーの 3D ビュー（scripts/view_enclosure.py）もこの色を読む
include <parts.scad>
use <stand.scad>
part = "all";
module show(n, c, all = true) if (part == n || (part == "all" && all)) color(c) children();
show("shell", "#26272a") shell();
show("floor", "#34363a") floor_plate();
show("boards", "#1f7a4a") boards();
show("glass", "#08090b") glass();
show("screen", "#24508f") screen();
show("dispback", "#1c5a8a") display_back();
show("black", "#141416") { jacks(); black_parts(); }
show("metal", "#c9ccd1") { metal(); nuts(); }
show("cooler", "#b4bac2") cooler();
show("knobs", "#3b3d42") knobs();
show("button", "#55585f") button_cap();
show("clampa", "#f2b705") clamp(0, 0);
show("clampb", "#f2b705") clamp(0, 1);
show("clampc", "#f2b705") clamp(1, 0);
show("clampd", "#f2b705") clamp(1, 1);
show("dsi", "#e08a1e") dsi_cable();
show("collar", "#c9ccd1") pot_collar();
show("shafts", "#c9ccd1") shafts();
show("midi", "#6a4bd8") midi_plug();
show("usbcable", "#0b57d0") usb_cable();
show("usbfront", "#1a9c8a") usb_front_cable();
show("plugs", "#4a4d53") plugs();
show("nano", "#17181a") nano_board();
show("velcro", "#2c2d31") velcro();
show("choco", "#3a3c42") choco_body();
show("chocosw", "#d5d7da") choco_sw();
show("chocoled", "#0a1a33") choco_led();
show("tuner", "#f3f3f1") tuner_body();
show("tunersw", "#d5d7da") tuner_sw();
show("tunerscreen", "#0a0a0c") tuner_screen();
// つまみの軸を切った場合の部品。普段の全体図には出さない
show("shaftscut", "#c9ccd1", all = false) shafts(pot_cut);
show("caps", "#2b2c30", all = false) caps();
// Audio IF なし版の台
show("standplate", "#34363a", all = false) stand_plate();
show("standlegs", "#d9a520", all = false) stand_legs();
show("standscrews", "#8d9196", all = false) stand_screws();
show("standposts", "#c9ccd1", all = false) stand_posts();
show("standdisp", "#08090b", all = false) stand_display();
show("standscreen", "#24508f", all = false) stand_screen();
show("standpi", "#1f7a4a", all = false) stand_pi();
show("standpiparts", "#c9ccd1", all = false) stand_pi_parts();
