// 部品どうしの重なりを調べる。結果が空なら重なりは無い（scripts/build_enclosure.sh が使う）
include <parts.scad>
use <stand.scad>
t = "";
e = 0.01;  // 接しているだけの面を重なりと数えないためのずれ
module down() translate([0, 0, -e]) children();

module boards_all() { boards(); metal(); jacks(); black_parts(); shafts(); pot_collar(); }
module display() { glass(); display_back(); }
module clamps() for (i = [0, 1], j = [0, 1]) clamp(i, j);
// 組み立ての最後に合わせる 2 つのかたまり
module upper() { shell(); clamps(); display(); button_cap(); }
module lower() { floor_plate(); boards_all(); cooler(); }

// 完成した状態
if (t == "upper-lower") intersection() { upper(); down() lower(); }
if (t == "shell-display") intersection() { shell(); down() display(); }
if (t == "shell-clamps") intersection() { shell(); down() clamps(); }
if (t == "display-clamps") intersection() { display(); down() clamps(); }
if (t == "shell-button") intersection() { shell(); button_cap(); }
if (t == "floor-boards") intersection() { down() floor_plate(); union() { boards_all(); cooler(); } }
if (t == "knobs-nuts") intersection() { union() { knobs(); nuts(); } union() { shell(); floor_plate(); } }

// 組み立ての途中: かたまりごと上からかぶせる
if (t == "assemble") intersection() { upper(); for (z = [e : 1.5 : 50]) translate([0, 0, -z]) lower(); }
if (t == "insert-display") intersection() { shell(); for (z = [e : 1.5 : 46]) translate([0, 0, -z]) display(); }

// 配線した状態
if (t == "power-plug") intersection() { power_plug(); union() { shell(); floor_plate(); jacks(); } }
if (t == "jack-plugs") intersection() { jack_plugs(); union() { shell(); floor_plate(); power_plug(); } }
if (t == "midi-plug") intersection() { midi_plug(19); union() { shell(); floor_plate(); } }
if (t == "usb-cable") intersection() { usb_cable(); union() { shell(); floor_plate(); clamps(); display(); boards_all(); nano_board(); } }
if (t == "usb-front-cable") intersection() { usb_front_cable(); union() { shell(); floor_plate(); clamps(); display(); boards_all(); cooler(); nano_board(); velcro(); choco_body(); choco_sw(); usb_cable(); } }
if (t == "dsi-cable") intersection() { dsi_cable(); union() { shell(); floor_plate(); clamps(); display(); boards_all(); cooler(); usb_cable(); usb_front_cable(); } }
// 天面が表示部を隠さない
if (t == "window") intersection() { shell(); translate([0, 0, -1]) linear_extrude(case_h + 2) projection() screen(); }

// 印刷と組み立てのずれ: 中身が前後左右に 0.25mm、上に 0.6mm ずれても本体に当たらない
if (t == "tolerance") intersection() { shell(); for (x = [-0.25, 0.25], y = [-0.25, 0.25], z = [-e, 0.6]) translate([x, y, z]) boards_all(); }

// 基板が底板の上で前後左右に 0.25mm ずれても、底板の突起や台に当たらない
if (t == "tolerance-floor") intersection() { down() floor_plate(); for (x = [-0.25, 0.25], y = [-0.25, 0.25]) translate([x, y, 0]) boards_all(); }

// 組み立ての順: DSI ケーブルは Pisound を載せる前に、Pi の端子へ真上から挿せる
if (t == "insert-dsi") intersection() { translate([px(63.8) - 0.5, py(47.6) - 6, pi_top + 4.2]) cube([1, 12, 40]); union() { cooler(); box_ps(15, 15 + pi_w, 0, pi_d, pi_z, pi_top); floor_plate(); } }

// ジャックのねじ部が、想定する高さのどこに来ても、本体と底板の穴に入る
if (t == "jack-range") intersection() { union() { shell(); down() floor_plate(); } for (x = jack_x) hull() for (d = jack_drop_range) at_ps(x, 59, ps_z - d) rotate([-90, 0, 0]) cylinder(d = 11, h = 8); }

if (t == "cooler-jack") intersection() { cooler(); jacks(); }
if (t == "cooler-others") intersection() { cooler(); union() { boards(); metal(); black_parts(); } }

// この検査が重なりを見つけられることの確認。必ず重なる
if (t == "selftest") intersection() { upper(); translate([2, 2, 0]) lower(); }

// Audio IF なし版の台。穴が印刷の誤差で細くなり、足が 1 本あたり前後左右に 0.2mm ずれても、ネジが通る
if (t == "stand-screws") intersection() { stand_plate(); for (x = [-0.2, 0.2], y = [-0.2, 0.2]) translate([0, 0, -e]) stand_screws([x, y], stand_screw[0] + stand_err); }
if (t == "stand-parts") intersection() { translate([0, 0, 2]) stand_plate(); union() { stand_pi(); stand_pi_parts(); stand_display(); } }
// くぼみが印刷の誤差で浅くなっても、ネジの頭が底から出ず、マジックテープを平らに貼れる
if (t == "stand-flush") intersection() { translate([-100, -100, -10]) cube([200, 200, 10]); translate([0, 0, -stand_err]) stand_screws(); }
