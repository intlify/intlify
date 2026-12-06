/**
 * @license MIT
 * @author kazuya kawaguchi (a.k.a. kazupon)
 */

import { createLocalizer } from 'intlify/runtime'

import * as app from './app'

const localizer = await createLocalizer({ locale: 'en' })
localizer.instantiate(app).render('Ada')
