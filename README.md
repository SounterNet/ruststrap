<p align="center">
  <img src="assets/logo/ruststrap-512.png" width="128" alt="โลโก้ Ruststrap">
</p>

# Ruststrap

ตัวเปิด Roblox ทางเลือกสำหรับ Windows 10 ขึ้นไป พอร์ตจาก [Corestrap](https://github.com/selvoxel/corestrap) (ชื่อเดิม Bloxstrap) ที่เขียนด้วย C#/WPF มาเป็นภาษา Rust ได้ไฟล์ .exe ไฟล์เดียวราว 10 MB และไม่ต้องติดตั้ง .NET

> พอร์ตนี้ไม่เป็นทางการ ทีม Corestrap ไม่ได้ทำหรือดูแล

## Build

ต้องมี [Rust](https://rustup.rs) จากนั้นรัน:

```powershell
powershell -ExecutionPolicy Bypass -File build.ps1
```

จะได้ `dist\Ruststrap.exe` สคริปต์ใช้ได้ทั้ง Rust แบบ MSVC และแบบ GNU แบบ GNU ไม่ต้องลง MinGW เพิ่ม เพราะมี `tools/mini-dlltool` ทำหน้าที่แทน

## ใช้งาน

เปิด `Ruststrap.exe` แล้วทำตามตัวติดตั้ง เมื่อติดตั้งแล้ว Ruststrap จะเป็นโปรแกรมที่เปิดลิงก์ Roblox จากเว็บ ถ้าถอนการติดตั้ง ลิงก์จะกลับไปหา Corestrap/Bloxstrap ถ้ามีอยู่ หรือตัวเปิดเดิมของ Roblox

ย้ายการตั้งค่าจาก Corestrap ได้ โดยคัดลอก `Settings.json` และโฟลเดอร์ `Modifications` กับ `CustomThemes` ไปไว้ใน `%LOCALAPPDATA%\Ruststrap`

## สิ่งที่พอร์ตมา

- ดาวน์โหลด ตรวจ MD5 ติดตั้ง และอัปเดต Roblox Player กับ Studio รวมถึงอัปเดตเบื้องหลังและ channel
- mod ไฟล์, ชุดสำเร็จ (เคอร์เซอร์ เสียง อีโมจิ ฉากหลัง), ฟอนต์กำหนดเอง และการคืนไฟล์เดิมเมื่อลบ mod
- Fast Flag พร้อมตัวแก้ไขและการนำเข้า JSON
- ติดตามกิจกรรมในเกม, ตำแหน่งเซิร์ฟเวอร์, ประวัติเกม, Discord Rich Presence และ BloxstrapRPC
- หน้าต่างบูตสแตรปเปอร์ 9 สไตล์ และธีมกำหนดเองที่ใช้ไฟล์ XML เดิมได้ พร้อมตัวแก้ไข
- ตัวติดตั้ง ถอนการติดตั้ง ทางลัด โปรแกรมที่เปิดคู่กับเกม และรองรับ 31 ภาษา

## ที่ต่างจากต้นฉบับ

| เรื่อง | Ruststrap |
| --- | --- |
| Analytics | ตัดออก ไม่ส่งข้อมูลไปที่ไหน |
| อัปเดตตัวเอง | ปิดไว้ เพราะ release ของ Corestrap เป็นคนละโปรแกรม ถ้ามี repo ของตัวเอง ให้ตั้ง `RUSTSTRAP_REPOSITORY=เจ้าของ/ชื่อ` ตอน build |
| กล่องข้อความ | ใช้ของ Windows แทนแบบ Fluent |
| ธีมกำหนดเอง | ยังไม่แสดงผลการหมุน/เอียง, blur, opacity mask และ `FontFamily` |
| ภาษาอาหรับ/เปอร์เซีย | แปลแล้ว แต่หน้าจอยังไม่กลับด้านขวาไปซ้าย |
| การย้ายข้อมูลจาก Bloxstrap รุ่นเก่า | ไม่มี |

และแก้บั๊กของเดิมบางจุด:

- ไม่ดาวน์โหลด `RobloxPlayerInstaller.exe` ที่ไม่ได้ใช้
- ถอนการติดตั้งแล้วไฟล์ .exe ไม่ค้าง และไม่ลบ mod เมื่อเลือกเก็บข้อมูลไว้
- ขนาดโปรแกรมใน Windows นับ Studio ด้วย

## ทดสอบ

```powershell
cargo test
```

Rust แบบ GNU ที่ไม่มี MinGW ต้องรัน `build.ps1` ก่อน แล้วตั้ง `RUSTFLAGS=-Cdlltool=<path ของ mini-dlltool.exe>` เทสต์ที่คุยกับเซิร์ฟเวอร์จริงของ Roblox รันด้วย `cargo test -- --ignored`

build แบบ debug รองรับตัวแปร `RUSTSTRAP_SANDBOX=<โฟลเดอร์>` ซึ่งเก็บไฟล์ ทางลัด และ registry ทั้งหมดแยกจากระบบจริง ใช้ลองติดตั้งหรือถอนได้โดยไม่กระทบเครื่อง

## โครงสร้างโค้ด

| ไฟล์ | มาจาก |
| --- | --- |
| `src/app.rs`, `launch_handler.rs`, `launch_settings.rs` | `App.xaml.cs`, `LaunchHandler.cs`, `LaunchSettings.cs` |
| `src/bootstrapper.rs` | `Bootstrapper.cs` |
| `src/roblox.rs` | `AppData/`, `RobloxInterfaces/`, `Models/Manifest/` |
| `src/installer.rs`, `registry.rs` | `Installer.cs`, `Utility/WindowsRegistry.cs` |
| `src/settings.rs`, `fast_flags.rs`, `mods.rs` | `JsonManager.cs`, `FastFlagManager.cs`, `Models/SettingTasks/` |
| `src/watcher.rs`, `activity.rs`, `discord.rs`, `tray.rs` | `Watcher.cs`, `Integrations/`, `NotifyIconWrapper.cs` |
| `src/theme_xml.rs`, `src/ui/custom_theme.rs` | `CustomDialog.*.cs` |
| `src/ui/` | `UI/` |
| `src/win.rs`, `frontend.rs` | การเรียก Windows API และกล่องข้อความ |

โลโก้อยู่ใน `assets/logo` แก้ไฟล์ SVG แล้วรัน `cargo run --manifest-path tools/render-logo/Cargo.toml` เพื่อสร้าง PNG และ ICO ใหม่

## เครดิตและสัญญาอนุญาต

[MIT](LICENSE) เช่นเดียวกับต้นฉบับ การออกแบบและฟีเจอร์ทั้งหมดเป็นผลงานของ pizzaboxer, Matt และผู้มีส่วนร่วมกับ Bloxstrap/Corestrap รายชื่อเต็มรวมถึงผู้แปลอยู่ในหน้า "เกี่ยวกับ" ของโปรแกรม ฟอนต์ Rubik และ Noto Sans Thai ใช้สัญญา SIL Open Font License

Roblox เป็นเครื่องหมายการค้าของ Roblox Corporation ซึ่งไม่มีส่วนเกี่ยวข้องกับโปรเจกต์นี้
