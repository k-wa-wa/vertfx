// 本体（天面と側面）と底板
include <dimensions.scad>
$fn = 40;

bosses = [[disp_x - 4.2, 8], [disp_x - 4.2, case_d - 8],
          [disp_x + disp_w + 3.7, 8], [disp_x + disp_w + 3.7, case_d - 7],
          [case_w - 8, 8]];
usb_notch_x = disp_x + disp_w - 17;

// 画面の押さえを留める柱（天面から下がる）
clamp_x = [disp_x - 4.2, disp_x + disp_w + 3.7];
clamp_y = [22, 54];
clamp_z = case_h - wall - disp_edge - disp_foam;  // 押さえの上面

// 底板の右奥は、奥の壁の外から横向きのネジで留める
back_screw = [case_w - 12, 8];  // X と Z

function px(x) = ps_right - x;  // Pisound の座標からケースの座標へ
function py(y) = ps_y + y;

// 角を斜めに落とした外形。inset だけ内側へ寄せ、c は寄せた後の落とし幅である
module outline(inset = 0, c = corner_cut) {
  a = inset; w = case_w - inset; d = case_d - inset;
  offset(1) offset(-1) polygon([[a + c, a], [w - c, a], [w, a + c], [w, d - c], [w - c, d], [a + c, d], [a, d - c], [a, a + c]]);
}
inner_cut = corner_cut + corner_wall * sqrt(2) - 2 * wall;

// 下へ開いた U 字の穴（奥の壁）
module u_back(x, z, d) hull() {
  translate([x, case_d + 1, z]) rotate([90, 0, 0]) cylinder(d = d, h = wall + 2);
  translate([x - d / 2, case_d - wall - 1, wall - 1]) cube([d, wall + 2, 1]);
}

module vents_front() for (i = [0:13]) hull() for (z = [14, 32])
  translate([px(94.3) + i * 5.2, -1, z]) rotate([-90, 0, 0]) cylinder(d = 2.6, h = wall + 2, $fn = 16);

module vents_back() for (i = [0:7]) hull() for (z = [14, 36])
  translate([px(100.3) + i * 5.2, case_d - wall - 1, z]) rotate([-90, 0, 0]) cylinder(d = 2.6, h = wall + 2, $fn = 16);

// 画面の位置を決める枠。天面の裏に付ける
module display_frame() {
  z = case_h - wall - 4; g = disp_gap; t = 1.2;
  for (x = [disp_x - g - t, disp_x + disp_w + g]) translate([x, disp_y + 6, z]) cube([t, disp_d - 12, 4.5]);
  for (x = [disp_x + 14, disp_x + disp_w - 26]) {
    translate([x, wall - 0.5, z]) cube([12, disp_y - g - wall + 0.5, 4.5]);
    translate([x, disp_y + disp_d + g, z]) cube([12, case_d - wall + 0.5 - disp_y - disp_d - g, 4.5]);
  }
}

module shell() difference() {
  union() {
    difference() {
      union() {
        translate([0, 0, wall]) linear_extrude(case_h - wall - edge_cut) outline();
        hull() {
          translate([0, 0, case_h - edge_cut - 0.01]) linear_extrude(0.01) outline();
          translate([0, 0, case_h - 0.01]) linear_extrude(0.01) outline(edge_cut, corner_cut - edge_cut * (2 - sqrt(2)));
        }
      }
      translate([0, 0, -1]) linear_extrude(case_h - wall + 1) outline(wall, inner_cut);
    }
    for (b = bosses) translate([b[0], b[1], wall]) cylinder(r = boss_r, h = case_h - wall - 1);
    for (x = clamp_x, y = clamp_y) translate([x, y, clamp_z]) cylinder(r = boss_r, h = case_h - 1 - clamp_z);
    display_frame();
  }
  for (x = clamp_x, y = clamp_y) translate([x, y, clamp_z - 1]) cylinder(d = insert_d, h = disp_edge + disp_foam + 1);
  // 右奥のネジ
  translate([back_screw[0], case_d + 1, back_screw[1]]) rotate([90, 0, 0]) { cylinder(d = 3.6, h = wall + 2); cylinder(d = 6.4, h = 2.6); }
  for (b = bosses) translate([b[0], b[1], 0]) cylinder(d = insert_d, h = wall + 7);
  // 画面の窓（外へ向かって広げる）
  vx = disp_x + (disp_w - view_w) / 2; vy = disp_y + (disp_d - view_d) / 2;
  hull() {
    translate([vx, vy, case_h - wall - 0.1]) cube([view_w, view_d, 0.1]);
    translate([vx - 2.5, vy - 2.5, case_h]) cube([view_w + 5, view_d + 5, 0.1]);
  }
  if (pot_open) for (y = pot_y) translate([px(pot_x), py(y), case_h - 5]) cylinder(d = pot_hole, h = 10);
  translate([px(button_x), py(button_y), case_h - 5]) cylinder(d = button_d + 2 * button_gap, h = 10);
  for (x = jack_x) u_back(px(x), ps_z - jack_drop, jack_open);
  // MIDI。基板の端が壁の内側にあるので、プラグの胴が壁を通り抜ける大きさにする
  hull() for (y = midi_y) translate([case_w - wall - 1, py(y), ps_z - midi_drop]) rotate([0, 90, 0]) cylinder(d = midi_open_d, h = wall + 2);
  // 電源（USB-C のプラグの胴が通る大きさ）
  translate([px(26.35) - 6.5, case_d - wall - 1, 6]) cube([13, wall + 2, 8]);
  // USB ケーブルの通し口
  u_back(usb_notch_x, wall + 2.5, 5);
  vents_front();
  vents_back();
  // 電源ボタンを押す棒
  translate([case_w - wall - 1, py(pwr_y), pi_top + pwr_z]) rotate([0, 90, 0]) cylinder(d = pwr_d + 0.6, h = wall + 2);
}

// Pisound のボタンを押す部品。つばがあるので、内側から入れて上へは抜けない
module button_cap() translate([px(button_x), py(button_y), 0]) {
  z = ps_top + button_top + 0.2;
  translate([0, 0, z]) cylinder(d = button_d + 3, h = 1.6);
  translate([0, 0, z]) cylinder(d = button_d, h = case_h + 1 - z);
  translate([0, 0, case_h + 1]) cylinder(d1 = button_d, d2 = button_d - 1.4, h = 0.7);
}

// Pi の電源ボタンを右側面から押す棒。つばがあるので外へは抜けない
module power_pin() translate([px(15 - pwr_out) + 0.2, py(pwr_y), pi_top + pwr_z]) rotate([0, 90, 0]) {
  cylinder(d = pwr_d, h = case_w + 1.2 - px(15 - pwr_out) - 0.2);
  translate([0, 0, case_w - wall - 2 - px(15 - pwr_out) - 0.2]) cylinder(d = 5, h = 1.5);
}

// 画面の縁を裏から押さえる棒。side は 0 が左、1 が右
module clamp(side) {
  y0 = clamp_y[0] - 6; len = clamp_y[1] - clamp_y[0] + 12; lap = 4;
  x0 = side == 0 ? clamp_x[0] - 3.4 : disp_x + disp_w - lap;
  x1 = side == 0 ? disp_x + lap : clamp_x[1] + 3.4;
  difference() {
    translate([x0, y0, clamp_z - 3]) cube([x1 - x0, len, 3]);
    for (y = clamp_y) translate([clamp_x[side], y, clamp_z - 4]) cylinder(d = 3.5, h = 5);
  }
}

// USB ケーブルを使わないときに通し口を塞ぐキャップ。底板を閉じる前に下から入れる
module cap_slice(d, h, y) translate([0, y, 0]) hull() {
  translate([0, 0, wall + 2.5]) rotate([90, 0, 0]) cylinder(d = d, h = h);
  translate([-d / 2, -h, wall + 0.1]) cube([d, h, 0.1]);
}
module usb_cap() translate([usb_notch_x, 0, 0]) {
  cap_slice(4.6, wall + 0.6, case_d + 0.3);
  cap_slice(8, 1, case_d + 1.2);
  cap_slice(8, 1, case_d - wall - 0.2);
}

module floor_plate() difference() {
  union() {
    linear_extrude(wall) outline();
    // ジャックの U 字を下から塞ぐ突起
    for (x = jack_x) difference() {
      translate([px(x) - jack_open / 2 + 0.3, case_d - wall, 0]) cube([jack_open - 0.6, wall, ps_z - jack_drop]);
      translate([px(x), case_d + 1, ps_z - jack_drop]) rotate([90, 0, 0]) cylinder(d = jack_open, h = wall + 2);
    }
    // Pi を留める柱
    for (x = [3.5, 61.5], y = [3.5, 52.5]) translate([px(15 + x), py(y), 0]) cylinder(d = 6, h = pi_z);
    // 電源ボタンの棒を下から支える台
    translate([px(12), py(pwr_y) - 3, 0]) difference() {
      cube([2.5, 6, pi_top + pwr_z]);
      translate([-1, 3, pi_top + pwr_z]) rotate([0, 90, 0]) cylinder(d = pwr_d + 0.4, h = 5);
    }
    // 右奥のネジを受ける台
    translate([back_screw[0] - 4, case_d - wall - 9.3, 0]) difference() {
      cube([8, 9, back_screw[1] + 4]);
      translate([4, 10, back_screw[1]]) rotate([90, 0, 0]) cylinder(d = insert_d, h = 8);
    }
    // USB ケーブルを結束バンドで留める柱
    translate([usb_notch_x - 4, case_d - 16, wall]) difference() {
      cube([8, 4, 8]); translate([-1, 1, 3]) cube([10, 2, 3]);
    }
  }
  for (b = bosses) translate([b[0], b[1], -1]) { cylinder(d = 3.4, h = 6); cylinder(d = 6.2, h = 2.8); }
  for (x = [3.5, 61.5], y = [3.5, 52.5]) translate([px(15 + x), py(y), -1]) { cylinder(d = 3.2, h = 20); cylinder(d = 5, h = 2.8); }
  translate([tape_margin[0], tape_margin[1], -1]) cube([case_w - 2 * tape_margin[0], case_d - 2 * tape_margin[1], 1 + tape_depth]);
}
