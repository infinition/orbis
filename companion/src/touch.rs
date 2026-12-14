// FT3168 touch controller driver.
// Reference: Arduino_FT3x68.h, I2C address 0x38.

use embedded_hal::i2c::I2c;

const FT3168_ADDR: u8 = 0x38;

const REG_FINGER_NUM: u8 = 0x02;
const REG_X1_H: u8 = 0x03;
const REG_X1_L: u8 = 0x04;
const REG_Y1_H: u8 = 0x05;
const REG_Y1_L: u8 = 0x06;
const REG_POWER_MODE: u8 = 0xA5;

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
    Tap,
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

    fn read_reg(&mut self, reg: u8) -> Result<u8, I::Error> {
        let mut buf = [0u8];
        self.i2c.write_read(FT3168_ADDR, &[reg], &mut buf)?;
        Ok(buf[0])
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), I::Error> {
        self.i2c.write(FT3168_ADDR, &[reg, val])
    }

    pub fn init(&mut self) -> Result<(), I::Error> {
        self.write_reg(REG_POWER_MODE, 0x01)
    }

    pub fn read(&mut self) -> Result<Option<TouchPoint>, I::Error> {
        let fingers = self.read_reg(REG_FINGER_NUM)?;
        if fingers == 0 {
            return Ok(None);
        }
        let x_h = self.read_reg(REG_X1_H)? as u16;
        let x_l = self.read_reg(REG_X1_L)? as u16;
        let y_h = self.read_reg(REG_Y1_H)? as u16;
        let y_l = self.read_reg(REG_Y1_L)? as u16;
        let x = ((x_h & 0x0F) << 8) | x_l;
        let y = ((y_h & 0x0F) << 8) | y_l;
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
                    let direction = if abs_dx < 30 && abs_dy < 30 {
                        SwipeDirection::Tap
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
                        SwipeDirection::Tap
                    };
                    Ok((None, Some(direction)))
                } else {
                    Ok((None, None))
                }
            }
        }
    }
}
