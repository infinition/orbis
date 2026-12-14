// FT3168 touch controller driver.
// Reference: Arduino_FT3x68.h, I2C address 0x38.

use embedded_hal::i2c::I2c;

const FT3168_ADDR: u8 = 0x38;

const REG_STATUS: u8 = 0x02;
const REG_POWER_MODE: u8 = 0xA5;

// FT3168 power modes written to 0xA5.
const POWER_ACTIVE: u8 = 0x00;

#[derive(Debug, Clone, Copy)]
pub struct TouchPoint {
    pub x: u16,
    pub y: u16,
    pub fingers: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SwipeDirection {
    Up,
    Down,
    Left,
    Right,
    Tap { x: u16, y: u16 },
}

pub struct Ft3168Touch<I> {
    i2c: I,
    tracking: bool,
    start_x: u16,
    start_y: u16,
    last_x: u16,
    last_y: u16,
}

impl<I: I2c> Ft3168Touch<I> {
    pub fn new(i2c: I) -> Self {
        Self {
            i2c,
            tracking: false,
            start_x: 0,
            start_y: 0,
            last_x: 0,
            last_y: 0,
        }
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), I::Error> {
        self.i2c.write(FT3168_ADDR, &[reg, val])
    }

    /// Put the controller into active scanning mode. It powers up in monitor
    /// mode on some boards and does not report touches until 0xA5 is cleared.
    pub fn init(&mut self) -> Result<(), I::Error> {
        self.write_reg(REG_POWER_MODE, POWER_ACTIVE)
    }

    pub fn read(&mut self) -> Result<Option<TouchPoint>, I::Error> {
        // Status + first point coordinates in one burst:
        // [0x02 status, 0x03 X1H, 0x04 X1L, 0x05 Y1H, 0x06 Y1L, 0x07 weight].
        let mut buf = [0u8; 6];
        self.i2c.write_read(FT3168_ADDR, &[REG_STATUS], &mut buf)?;
        let fingers = buf[0] & 0x0F;
        if fingers == 0 {
            return Ok(None);
        }
        let x = (((buf[1] & 0x0F) as u16) << 8) | buf[2] as u16;
        let y = (((buf[3] & 0x0F) as u16) << 8) | buf[4] as u16;
        Ok(Some(TouchPoint { x, y, fingers }))
    }

    pub fn poll(&mut self) -> Result<(Option<TouchPoint>, Option<SwipeDirection>), I::Error> {
        let point = self.read()?;
        match point {
            Some(tp) => {
                if !self.tracking {
                    self.tracking = true;
                    self.start_x = tp.x;
                    self.start_y = tp.y;
                }
                self.last_x = tp.x;
                self.last_y = tp.y;
                Ok((Some(tp), None))
            }
            None => {
                if self.tracking {
                    self.tracking = false;
                    let dx = self.last_x as i32 - self.start_x as i32;
                    let dy = self.last_y as i32 - self.start_y as i32;
                    let abs_dx = dx.unsigned_abs();
                    let abs_dy = dy.unsigned_abs();
                    let tap = SwipeDirection::Tap {
                        x: self.start_x,
                        y: self.start_y,
                    };
                    let direction = if abs_dx < 30 && abs_dy < 30 {
                        tap
                    } else if abs_dx > abs_dy * 3 / 2 {
                        if dx > 0 {
                            SwipeDirection::Right
                        } else {
                            SwipeDirection::Left
                        }
                    } else if abs_dy > abs_dx * 3 / 2 {
                        if dy > 0 {
                            SwipeDirection::Down
                        } else {
                            SwipeDirection::Up
                        }
                    } else {
                        tap
                    };
                    Ok((None, Some(direction)))
                } else {
                    Ok((None, None))
                }
            }
        }
    }
}
