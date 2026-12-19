import puppeteer from 'puppeteer';

const viewports = [
  { name: '1440', width: 1440, height: 900 },
  { name: '375', width: 375, height: 812 }
];

(async () => {
  const browser = await puppeteer.launch({ headless: 'new' });
  
  for (const viewport of viewports) {
    const page = await browser.newPage();
    await page.setViewport({ width: viewport.width, height: viewport.height, deviceScaleFactor: 1 });
    await page.goto('http://localhost:5173', { waitUntil: 'networkidle2', timeout: 30000 });
    
    // Scroll para garantir lazy load
    await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
    await page.waitForTimeout(500);
    await page.evaluate(() => window.scrollTo(0, 0));
    
    // Screenshot full page
    const path = `site/public/screenshot-${viewport.name}px.png`;
    await page.screenshot({ path, fullPage: true });
    console.log(`✓ Captured ${path}`);
    
    await page.close();
  }
  
  await browser.close();
})().catch(console.error);
