# fpga-rust

GUI terminal สำหรับควบคุม Basys 3 FPGA ผ่าน Serial (UART) เขียนด้วย Rust + [egui](https://github.com/emilk/egui)

---

## Features

- เลือก Serial port และ baud rate ผ่าน UI
- ควบคุม **Thruster 4 ตัว** ด้วย slider (0–1000 ms)
- ควบคุม **Damper** เปิด/ปิด ด้วยปุ่ม toggle
- **Packet preview แบบ live** — แสดงทุก byte ก่อนกด Send พร้อมสีตามฟิลด์
- Console แสดง hex dump ของ packet ที่ส่งออกไปทุกครั้ง

---

## Requirements

| Tool | Version |
|------|---------|
| Rust | ≥ 1.85 (edition 2024) |
| eframe | 0.31 |
| serialport | 4 |

Linux ต้องเพิ่ม permission เข้า group `dialout` (หรือ `uucp`) ก่อน:

```bash
sudo usermod -aG dialout $USER
# logout แล้ว login ใหม่
```

---

## Build & Run

```bash
cargo build --release
cargo run --release
```

---

## Packet Format

ทุกครั้งที่กด **Send** จะส่ง binary packet ขนาด **11 bytes** ออกทาง serial:

```
Offset  Size  Type    Description
──────────────────────────────────────────────────────────
0       1     u8      Header: 0xAA (sync byte)
1       1     u8      Flags: bit0 = damper (1 = open, 0 = close)
2       2     u16 LE  Thruster 0 duration (0–1000 ms)
4       2     u16 LE  Thruster 1 duration (0–1000 ms)
6       2     u16 LE  Thruster 2 duration (0–1000 ms)
8       2     u16 LE  Thruster 3 duration (0–1000 ms)
10      1     u8      Checksum: XOR ของ bytes [1..9]
──────────────────────────────────────────────────────────
Total: 11 bytes
```

ตัวอย่าง packet (T0=500ms, T1=0ms, T2=0ms, T3=0ms, damper=open):

```
AA  01  F4 01  00 00  00 00  00 00  F4
HDR FLG  T0    T1     T2     T3    XOR
```

> Checksum คำนวณจาก XOR ของทุก byte ในช่วง offset **1 ถึง 9 (inclusive)** ใช้ตรวจ data corruption
>
> ตัวอย่างข้างบน: `01 ^ F4 ^ 01 = F4` (byte `01` สองตัว — flags กับ T0 high byte — XOR หักล้างกัน)

## FPGA Side (รับ packet)

FPGA ควร implement state machine รอ sync byte `0xAA` แล้วอ่าน 10 bytes ต่อมา จากนั้น verify checksum:

```
expected_csum = byte[1] XOR byte[2] XOR ... XOR byte[9]
if expected_csum == byte[10] → packet valid
```
