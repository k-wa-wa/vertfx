// 中に入る部品と、周りの機材の模型。見た目と干渉の確認だけに使い、印刷しない
include <case.scad>

module at_ps(x, y, z) translate([px(x), py(y), z]) children();
// Pisound の座標で範囲を指定した箱
module box_ps(x0, x1, y0, y1, z0, z1) translate([px(x1), py(y0), z0]) cube([x1 - x0, y1 - y0, z1 - z0]);

module boards() {
  translate([px(ps_w), py(0), ps_z]) linear_extrude(ps_t) offset(3) offset(-3) square([ps_w, ps_d]);
  box_ps(15, 15 + pi_w, 0, pi_d, pi_z, pi_top);
}
disp_top = case_h - wall - disp_foam;
module glass() translate([disp_x, disp_y, disp_top - disp_edge]) cube([disp_w, disp_d, disp_edge]);
module screen() translate([disp_x + (disp_w - view_w) / 2 + view_off[0], disp_y + (disp_d - view_d) / 2 + view_off[1], disp_top]) cube([view_w, view_d, 0.2]);
// 画面の裏: 部品は基板の全面にあるものとして扱う。四隅の柱を足す
module display_back() {
  z = disp_top - disp_edge;
  translate([disp_x + 1, disp_y + 1, z - disp_parts]) cube([disp_w - 2, disp_d - 2, disp_parts]);
  for (i = [0, 1], j = [0, 1]) translate([post(i, j)[0], post(i, j)[1], z - post_h]) cylinder(d = post_d, h = post_h);
}
// 画面と Pi をつなぐ DSI ケーブル。幅は画面側 16、Pi 側 12。画面の差し込み口は箱の内側（下）を向く。余りを画面の裏で
// 1 往復たたんでから Pi へ向かう。前後に 23mm ほど寄せる必要があり、曲げ方は仮
dsi_yd = disp_y + disp_d / 2 + dsi_y;
dsi_path = [[disp_x + dsi_x, dsi_yd, disp_top - disp_edge - disp_parts - 0.3, 16], [disp_x + dsi_x, dsi_yd, 18, 16],
            [72, dsi_yd, 18, 16], [72, dsi_yd, 23, 16],
            [30, dsi_yd, 23, 16], [30, dsi_yd, 28, 16], [disp_x + disp_w + 2, dsi_yd, 28, 16],
            [disp_x + disp_w + 9, dsi_yd + 1, ps_z - 4, 16],
            [px(66), py(47.6), ps_z - 4, 12], [px(63.8), py(47.6), pi_top + 18, 12], [px(63.8), py(47.6), pi_top + 4.4, 12]];
module dsi_run(p) for (i = [0:len(p) - 2]) hull() for (q = [p[i], p[i + 1]]) translate([q[0], q[1], q[2]]) cube([0.4, q[3], 0.4], center = true);
module dsi_cable() dsi_run(dsi_path);
function dsi_used(i = 0) = i > len(dsi_path) - 2 ? 0 :
  norm([for (k = [0:2]) dsi_path[i + 1][k] - dsi_path[i][k]]) + dsi_used(i + 1);
// 道のりは端子の口までなので、両端の差し込み分を足して比べる
assert(dsi_used() + 2 * dsi_plug <= dsi_len, str("DSI ケーブルが足りない: 差し込み分を含めて ", dsi_used() + 2 * dsi_plug, "mm"));
module jacks() for (x = jack_x) box_ps(x - 9.1, x + 9.1, 32.5, 59, ps_z - jack_low, ps_z);
module black_parts() {
  for (y = midi_y) difference() {
    box_ps(0, 13.4, y - 10.6, y + 10.6, ps_z - 21, ps_z);
    translate([px(5), py(y), ps_z - midi_drop]) rotate([0, 90, 0]) difference() { cylinder(d = 15, h = 9); cylinder(d = 9, h = 9); }
  }
  box_ps(22, 73, 1, 6, pi_top, ps_z);
  box_ps(24.3, 31, 14.7, 21.4, ps_top, ps_top + 2.6);
  at_ps(button_x, button_y, ps_top) cylinder(d = 3.2, h = button_top);
  for (y = pot_y) at_ps(pot_x, y, ps_top) translate([-6.6, -6, 0]) cube([13.2, 15.5, pot_body]);
}
// ジャックのナット。本体をかぶせた後に付ける
module nuts() for (x = jack_x) at_ps(x, 62.4, ps_z - jack_drop) rotate([-90, 0, 0]) difference() { cylinder(d = 14, h = 1.9, $fn = 6); translate([0, 0, -1]) cylinder(d = 11, h = 4); }
module metal() {
  for (x = jack_x) at_ps(x, 59, ps_z - jack_drop) rotate([-90, 0, 0]) difference() {
    cylinder(d = 11, h = 5.3);
    cylinder(d = 6.4, h = 9);
  }
  box_ps(81.8, 103.2, 37.9, 53.8, pi_top - 1, pi_top + 13.5);          // LAN
  box_ps(86.2, 103.5, 2.1, 15.9, pi_top, pi_top + 15.6);               // USB
  box_ps(86.2, 103.7, 20.1, 33.7, pi_top, pi_top + 16.8);
  box_ps(21.9, 30.8, 49.4, 57.2, pi_top, pi_top + 3.2);                // USB-C
  // micro HDMI（開いた口の幅 7.4、基板の端から 1.75 出る）と DSI の端子、SD カード。どれも公式図面から読んだ
  for (x = [40.8, 54.2]) box_ps(x - 3.7, x + 3.7, 49.1, 57.75, pi_top, pi_top + 3.4);
  for (x = [63.8, 70]) box_ps(x - 1.5, x + 1.5, 39.8, 55.3, pi_top, pi_top + 4.1);
  box_ps(13.2, 29, 22.4, 33.4, pi_z - 1.6, pi_z);
  for (x = [18.5, 76.5], y = [3.5, 52.5]) at_ps(x, y, pi_top) cylinder(d = 5, h = stack_gap, $fn = 6);
}
// 公式クーラー。土台は Pi の SoC の上に載る
module cooler() translate([px(15 + 61.5 + 2.7), py(6.7), pi_top + cooler_z]) {
  // 土台は、DSI の端子をよけて角が斜めに落ちている（公式図面）
  linear_extrude(1.5) polygon([[0, 0.2], [57.2, 0.2], [57.2, 40], [27.5, 40], [18.2, 31.2], [0, 31.2]]);
  for (p = [[2.7, 2.8], [60.7, 39.8]]) translate([p[0], p[1], 0]) cylinder(d = 6, h = 10.4, $fn = 6);  // ばね付きのピン
  for (i = [0:5]) translate([38.5 + i * 3.4, 0, 0]) cube([1.5, 40, cooler_fin - cooler_z]);
  difference() { translate([6.6, 0.8, 1.5]) cube([30, 30, cooler_fan - cooler_z - 1.5]); translate([21.6, 15.8, 4]) cylinder(d = 23, h = 9); }
  translate([21.6, 15.8, 1.5]) cylinder(d = 10, h = cooler_fan - cooler_z - 2.5);
}
module pot_collar() for (y = pot_y) at_ps(pot_x, y, ps_top + pot_body) cylinder(d = 7, h = 2);
module shafts(h = pot_shaft) for (y = pot_y) at_ps(pot_x, y, ps_top) difference() {
  cylinder(d = 6, h = h);
  if (h < pot_shaft) translate([-0.6, -4, h - 1]) cube([1.2, 8, 2]);  // ドライバーで回す溝
}
// 軸を切ったあとの穴を塞ぐふた
module caps() for (y = pot_y) at_ps(pot_x, y, case_h) { cylinder(d1 = 11, d2 = 10, h = 0.8); translate([0, 0, -0.8]) cylinder(d = 7.4, h = 0.9); }
module knobs() {
  for (y = pot_y) at_ps(pot_x, y, case_h + 0.6) difference() {
    union() { cylinder(d = 16, h = 13); cylinder(d = 16.6, h = 8, $fn = 24); }
    translate([-0.5, 2, 12.4]) cube([1, 8, 3]);
  }
}

module path(p, d) for (i = [0:len(p) - 2]) hull() { translate(p[i]) sphere(d = d, $fn = 14); translate(p[i + 1]) sphere(d = d, $fn = 14); }
module usb_cable() {
  z = pi_top + 12;
  x = px(103.7) - usb_plug;
  translate([x, py(20), z - 4]) cube([usb_plug - 0.01, 14, 8]);
  path([[x + 1, py(27), z], [x - 7, py(30), z - 1], [x - 7, case_d - 20, 12], [x, case_d - 15, 9], [usb_notch_x, case_d - 12, wall + 2.6], [usb_notch_x, case_d + 8, wall + 2.6], [usb_notch_x - 8, case_d + 16, 0], [-10, case_d + 14, 4], [-12, case_d, 4], [-12, -30, 4], [6, -40, 4]], usb_d);
}
// 手前の通し口から Chocolate Plus へつなぐ USB ケーブル。Pi の手前側の端子に挿し、余りを画面の下で 1 周させる
module usb_front_cable() {
  z = pi_top + 12;
  x = px(103.7) - usb_plug;
  function arc(cx, cy, r, a, b, z0, z1) = [for (i = [0:8]) let (t = i / 8, g = a + (b - a) * t) [cx + r * cos(g), cy + r * sin(g), z0 + (z1 - z0) * t]];
  translate([x, py(2), z - 4]) cube([usb_plug - 0.01, 14, 8]);
  path(concat([[x + 1, py(9), z], [x - 7, py(9), z - 2]],
              arc(66, py(9) + 10, 10, -90, -270, 13, 6), arc(usb_front_x - 10, py(9) + 10, 10, 90, 0, 6, wall + 2.6),
              [[usb_front_x, -1, wall + 2.6]], arc(usb_front_x - 12, -1.5, 12, 0, -90, wall + 2.6, 6), [[bx + 12 + choco_usb + 23, -13.5, 6]]), usb_d);
  // Chocolate Plus 側の L 字プラグ。大きさは商品写真からの推定
  translate([bx + 12 + choco_usb, by + 6 + choco[1], 6]) {
    translate([-5, 0.02, -2.6]) cube([10, 7, 5.2]);
    translate([-6, 7, 0]) rotate([0, 90, 0]) cylinder(d = 9, h = 30);
  }
}
module power_plug() translate([px(26.35) - 5.5, case_d - 4, 7]) cube([11, 22, 6]);
module jack_plugs() {
  z = ps_z - jack_drop;
  translate([px(jack_x[0]) - 8, case_d + 2.5, z - 7]) cube([30, 14, 14]);
  translate([px(jack_x[1]) - 22, case_d + 2.5, z - 7]) cube([30, 14, 14]);
}
module plugs() {
  z = ps_z - jack_drop;
  jack_plugs();
  path([[px(jack_x[0]) + 20, case_d + 9.5, z], [case_w + 20, case_d + 8, z - 4], [case_w + 38, 58, z - 4], [case_w + 38, 22, z - 2]], 5);
  path([[px(jack_x[1]) - 20, case_d + 9.5, z], [130, case_d + 16, z], [120, case_d + 60, 0]], 5);
  // 電源
  power_plug();
  path([[px(26.35), case_d + 18, 10], [px(26.35) + 4, case_d + 60, 0]], 4);
}
// MIDI の L 字プラグ。奥まで挿した位置に置く（曲がりから先の形は仮）
module midi_plug(d = midi_plug_d) translate([ps_right, py(midi_y[0]), ps_z - midi_drop]) {
  rotate([0, 90, 0]) cylinder(d = d, h = 22);
  translate([14, 0, 0]) rotate([90, 0, 0]) cylinder(d = 14, h = 24);
  path([[14, -22, 0], [14, -44, -19], [6, -62, -19], [-5, -66, -19]], 5);
}

bx = -4; by = -(nano[1] - case_d - 2); bz = -nano[2] - 2;  // ボードの左・手前・下
module nano_board() translate([bx, by, bz]) difference() {
  linear_extrude(nano[2]) offset(6) offset(-6) square([nano[0], nano[1]]);
  translate([12, nano_rail[0], -1]) cube([nano[0] - 24, nano_rail[1], 60]);
  translate([5, 5, -1]) cube([nano[0] - 10, nano[1] - 10, nano[2] - 2]);
}
module velcro() for (y = [4, nano_rail[0] + nano_rail[1] + 2]) translate([bx + 12, by + y, bz + nano[2]]) cube([nano[0] - 24, 44, 2]);
module choco_body() translate([bx + 12, by + 6, -2]) translate([0, 0, 2]) linear_extrude(choco[2]) offset(2) offset(-2) square([choco[0], choco[1]]);
module choco_sw() for (x = [18, 76, 136, 194]) translate([bx + 12 + x, by + 24, choco[2]]) { cylinder(d = 16, h = 3, $fn = 6); cylinder(d = 10, h = choco_top - choco[2]); }
module choco_led() translate([bx + 12 + 98, by + 14, choco[2]]) cube([16, 20, 0.4]);
module tuner_body() translate([bx + 276, by + 24, 0]) linear_extrude(tuner[2] - 12) offset(7) offset(-7) square([tuner[0], tuner[1]]);
module tuner_sw() translate([bx + 276 + 25.5, by + 24 + 20, tuner[2] - 12]) { cylinder(d = 16, h = 3, $fn = 6); cylinder(d = 10, h = 12); }
module tuner_screen() translate([bx + 276 + 5, by + 24 + 56, tuner[2] - 12]) cube([41, 31, 0.4]);
