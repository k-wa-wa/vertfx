// 部品どうしの重なりを調べる。結果が空なら重なりは無い（scripts/build_enclosure.sh が使う）
include <parts.scad>
t = "";
e = 0.01;  // 接しているだけの面を重なりと数えないためのずれ
module down() translate([0, 0, -e]) children();

module boards_all() { boards(); metal(); jacks(); black_parts(); shafts(); pot_collar(); }
module display() { glass(); display_back(); }
module clamps() for (i = [0, 1], j = [0, 1]) clamp(i, j);
// 組み立ての最後に合わせる 2 つのかたまり
module upper() { shell(); clamps(); display(); button_cap(); }
module lower() { floor_plate(); boards_all(); cooler(); power_pin(); }

// 完成した状態
if (t == "upper-lower") intersection() { upper(); down() lower(); }
if (t == "shell-display") intersection() { shell(); down() display(); }
if (t == "shell-clamps") intersection() { shell(); down() clamps(); }
if (t == "display-clamps") intersection() { display(); down() clamps(); }
if (t == "shell-button") intersection() { shell(); button_cap(); }
if (t == "shell-usb-cap") intersection() { shell(); usb_cap(); }
if (t == "floor-boards") intersection() { down() floor_plate(); union() { boards_all(); cooler(); } }
if (t == "floor-power-pin") intersection() { floor_plate(); power_pin(); }
if (t == "power-pin-boards") intersection() { power_pin(); union() { boards_all(); cooler(); } }
if (t == "knobs-nuts") intersection() { union() { knobs(); nuts(); } union() { shell(); floor_plate(); } }

// 組み立ての途中: かたまりごと上からかぶせる
if (t == "assemble") intersection() { upper(); for (z = [e : 1.5 : 50]) translate([0, 0, -z]) lower(); }
if (t == "assemble-usb-cap") intersection() { usb_cap(); for (z = [e : 1.5 : 50]) translate([0, 0, -z]) { boards_all(); floor_plate(); } }
if (t == "insert-display") intersection() { shell(); for (z = [e : 1.5 : 46]) translate([0, 0, -z]) display(); }
if (t == "insert-power-pin") intersection() { floor_plate(); for (z = [0 : 1 : 20]) translate([0, 0, z]) power_pin(); }

// 配線した状態
if (t == "power-plug") intersection() { power_plug(); union() { shell(); floor_plate(); jacks(); } }
if (t == "jack-plugs") intersection() { jack_plugs(); union() { shell(); floor_plate(); power_plug(); } }
if (t == "midi-plug") intersection() { midi_plug(19); union() { shell(); floor_plate(); power_pin(); } }
if (t == "usb-cable") intersection() { usb_cable(); union() { shell(); floor_plate(); clamps(); display(); boards_all(); nano_board(); } }
if (t == "dsi-cable") intersection() { dsi_cable(); union() { shell(); floor_plate(); clamps(); glass(); boards_all(); cooler(); usb_cable(); } }

// 印刷と組み立てのずれ: 中身が前後左右に 0.25mm、上に 0.6mm ずれても本体に当たらない
if (t == "tolerance") intersection() { shell(); for (x = [-0.25, 0.25], y = [-0.25, 0.25], z = [-e, 0.6]) translate([x, y, z]) boards_all(); }

// 基板が底板の上で前後左右に 0.25mm ずれても、底板の突起や台に当たらない
if (t == "tolerance-floor") intersection() { down() floor_plate(); for (x = [-0.25, 0.25], y = [-0.25, 0.25]) translate([x, y, 0]) boards_all(); }

// 組み立ての順: DSI ケーブルは Pisound を載せる前に、Pi の端子へ真上から挿せる
if (t == "insert-dsi") intersection() { translate([px(63.8) - 0.5, py(47.6) - 6, pi_top + 4.2]) cube([1, 12, 40]); union() { cooler(); box_ps(15, 15 + pi_w, 0, pi_d, pi_z, pi_top); floor_plate(); } }

// クーラーとジャックは計算では当たる（README の「計測待ち」）。ほかの部品には当たらず、重なりが 2mm を超えないこと
if (t == "known-cooler-jack") intersection() { cooler(); jacks(); }
if (t == "cooler-jack-limit") intersection() { translate([0, 0, -2]) cooler(); jacks(); }
if (t == "cooler-others") intersection() { cooler(); union() { boards(); metal(); black_parts(); } }

// この検査が重なりを見つけられることの確認。必ず重なる
if (t == "selftest") intersection() { upper(); translate([2, 2, 0]) lower(); }
