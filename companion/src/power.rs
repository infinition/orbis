// AXP2101 power management wrapper.
// Reference: 05_LVGL_AXP2101_ADC_Data.ino

use embedded_hal::i2c::I2c;

const AXP2101_ADDR: u8 = 0x34;

const REG_STATUS1: u8 = 0x00;
const REG_STATUS2: u8 = 0x01;
const REG_DC_ONOFF: u8 = 0x80;
const REG_DC_VOL0: u8 = 0x82;
const REG_LDO_ONOFF0: u8 = 0x90;
const REG_LDO_VOL0: u8 = 0x92;
const REG_ADC_ENABLE: u8 = 0x30;
const REG_IRQ_ENABLE0: u8 = 0x40;
const REG_IRQ_ENABLE1: u8 = 0x41;
const REG_IRQ_ENABLE2: u8 = 0x42;
const REG_IRQ_STATUS0: u8 = 0x48;
const REG_IRQ_STATUS1: u8 = 0x49;
const REG_IRQ_STATUS2: u8 = 0x4A;
const REG_VBAT_H: u8 = 0x34;
const REG_VBAT_L: u8 = 0x35;
const REG_BAT_PERCENT: u8 = 0xA4;
const REG_CHG_STATUS: u8 = 0x01;

pub struct Axp2101Power<I> {
    i2c: I,
}

impl<I: I2c> Axp2101Power<I> {
    pub fn new(i2c: I) -> Self {
        Self { i2c }
    }

    fn read_reg(&mut self, reg: u8) -> Result<u8, I::Error> {
        let mut buf = [0u8];
        self.i2c.write_read(AXP2101_ADDR, &[reg], &mut buf)?;
        Ok(buf[0])
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), I::Error> {
        self.i2c.write(AXP2101_ADDR, &[reg, val])
    }

    pub fn init(&mut self) -> Result<(), I::Error> {
        // DC1 = 3.3 V main rail: value = (3300 - 1500) / 100 = 18.
        self.write_reg(REG_DC_VOL0, 18)?;
        let dc_ctrl = self.read_reg(REG_DC_ONOFF)?;
        self.write_reg(REG_DC_ONOFF, dc_ctrl | 0x01)?;

        // ALDO1 = 3.3 V display/peripheral rail: value = (3300 - 500) / 100 = 28.
        self.write_reg(REG_LDO_VOL0, 28)?;
        let ldo_ctrl = self.read_reg(REG_LDO_ONOFF0)?;
        self.write_reg(REG_LDO_ONOFF0, ldo_ctrl | 0x01)?;

        // Disable IRQs and clear status.
        self.write_reg(REG_IRQ_ENABLE0, 0x00)?;
        self.write_reg(REG_IRQ_ENABLE1, 0x00)?;
        self.write_reg(REG_IRQ_ENABLE2, 0x00)?;
        self.write_reg(REG_IRQ_STATUS0, 0xFF)?;
        self.write_reg(REG_IRQ_STATUS1, 0xFF)?;
        self.write_reg(REG_IRQ_STATUS2, 0xFF)?;

        // Enable VBAT + VBUS + VSYS ADC, drop temp to save power.
        self.write_reg(REG_ADC_ENABLE, 0b00001101)?;
        Ok(())
    }

    pub fn get_battery_percent(&mut self) -> Result<u8, I::Error> {
        self.read_reg(REG_BAT_PERCENT)
    }

    pub fn get_battery_voltage(&mut self) -> Result<u16, I::Error> {
        let high = self.read_reg(REG_VBAT_H)? as u16;
        let low = self.read_reg(REG_VBAT_L)? as u16;
        Ok(((high << 8) | low) & 0x3FFF)
    }

    pub fn is_charging(&mut self) -> Result<bool, I::Error> {
        let status = self.read_reg(REG_CHG_STATUS)?;
        let chg = (status >> 5) & 0x07;
        Ok(chg >= 1 && chg <= 3)
    }

    pub fn is_vbus_in(&mut self) -> Result<bool, I::Error> {
        let status = self.read_reg(REG_STATUS1)?;
        Ok(status & 0x20 != 0)
    }
}
